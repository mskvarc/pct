//! The AVX-512 kernels, an experiment compiled only under `--cfg pct_avx512` and used only where the CPU has the
//! AVX-512 foundation, byte and word lanes, vector lengths, byte permutes and compress (VBMI and VBMI2), the bit shuffle
//! (BITALG), BMI2 and POPCNT, so that no build depends on them until they are measured on AVX-512 hardware.
//!
//! They are not the sixteen-lane kernels made wider. A lane test gives a mask register directly, so the masks of `%`,
//! of hex digits and of escapes are integer arithmetic, with no `movemask`. A masked load reads any length up to 64
//! bytes with no fault past the slice, so input of every length is one block, with no gather, no overlapping loads and
//! no scalar loop for the shortest. Decoding compresses the kept lanes into a register, never into memory, where Zen 4
//! runs the compress slowly, and stores what it needs.
#![expect(
    clippy::inline_always,
    reason = "the vector methods must inline into the functions compiled with the AVX-512 features"
)]

use crate::scan::{
    AsciiBits,
    Escapes,
    Filled,
    HighBytes,
    NoRoom,
    ScanClass,
    Spelling,
    mode::Mode,
    simd::{
        decoder::Stored,
        encoder::{RUN, hex_digits},
    },
};
use core::{
    arch::x86_64::{
        __m512i,
        _mm512_add_epi8,
        _mm512_and_si512,
        _mm512_bitshuffle_epi64_mask,
        _mm512_cmpeq_epi8_mask,
        _mm512_cmple_epu8_mask,
        _mm512_loadu_si512,
        _mm512_mask_add_epi8,
        _mm512_mask_blend_epi8,
        _mm512_mask_mov_epi8,
        _mm512_mask_storeu_epi8,
        _mm512_maskz_compress_epi8,
        _mm512_maskz_loadu_epi8,
        _mm512_maskz_mov_epi8,
        _mm512_movepi8_mask,
        _mm512_or_si512,
        _mm512_permutexvar_epi8,
        _mm512_set1_epi8,
        _mm512_set1_epi64,
        _mm512_shuffle_i32x4,
        _mm512_slli_epi16,
        _mm512_srli_epi16,
        _mm512_storeu_si512,
        _mm512_sub_epi8,
        _mm512_test_epi8_mask,
        _pdep_u64,
    },
    hint,
};

/// Compiles the items it is given with every feature the kernels of this module use, the features [`avx512`] detects:
/// the one place that names them for `#[target_feature]`, beside the one that detects them.
macro_rules! with_features {
    ($($item:item)*) => {$(
        #[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vbmi,avx512vbmi2,avx512bitalg,bmi2,popcnt")]
        $item
    )*};
}

/// Whether the CPU runs the AVX-512 kernels, detected once and kept: 0 before the detection, 1 without, 2 with.
#[inline]
pub(crate) fn avx512() -> bool {
    use core::sync::atomic::{AtomicU8, Ordering};

    static AVX512: AtomicU8 = AtomicU8::new(0);
    match AVX512.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => {
            let has = std::is_x86_feature_detected!("avx512f")
                && std::is_x86_feature_detected!("avx512bw")
                && std::is_x86_feature_detected!("avx512vl")
                && std::is_x86_feature_detected!("avx512vbmi")
                && std::is_x86_feature_detected!("avx512vbmi2")
                && std::is_x86_feature_detected!("avx512bitalg")
                && std::is_x86_feature_detected!("bmi2")
                && std::is_x86_feature_detected!("popcnt");
            AVX512.store(if has { 2 } else { 1 }, Ordering::Relaxed);
            has
        }
    }
}

with_features! {
    /// The escape check, with AVX-512.
    pub(crate) fn validate_avx512(bytes: &[u8]) -> Result<(), usize> {
        validate(Avx512::new(), bytes)
    }

    /// The decoding of input shorter than 64 bytes in mode `M`, with AVX-512.
    pub(crate) fn decode_small_avx512<M: Mode, F: Stored>(finish: F) -> F::Answer {
        decode_small::<M, F>(Avx512::new(), finish)
    }

    /// The decoder in mode `M`, with AVX-512.
    pub(crate) fn decode_avx512<M: Mode>(src: &[u8], out: &mut [u8]) -> Filled {
        decode::<M>(Avx512::new(), src, out)
    }

    /// The class scan, with AVX-512.
    pub(crate) fn find_stop_avx512(hay: &[u8], class: &ScanClass) -> usize {
        find_stop(Avx512::new(), hay, class)
    }

    /// The count of the bytes a class stops at, with AVX-512.
    pub(crate) fn count_stops_avx512(hay: &[u8], class: &ScanClass) -> usize {
        count_stops(Avx512::new(), hay, class)
    }

    /// The escaping kernel, with AVX-512.
    pub(crate) fn encode_avx512(src: &[u8], escapes: &Escapes, out: &mut [u8]) -> (usize, usize) {
        encode(Avx512::new(), src, escapes, out)
    }

    /// The mask of the bytes a class stops at among fewer than 64, with AVX-512.
    pub(crate) fn stops_small_avx512(src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
        stops(Avx512::new(), src, ascii, high)
    }

    /// The escaping of input shorter than 64 bytes into a buffer, with AVX-512.
    pub(crate) fn escape_small_avx512(src: &[u8], stops: u64, spelling: Spelling, out: &mut [u8]) -> usize {
        escape_small(Avx512::new(), src, stops, spelling, out)
    }
}

/// Sixty-four bytes in an AVX-512 register. A value exists only where the CPU has the features of the level.
#[derive(Clone, Copy)]
struct Zmm(__m512i);

/// The proof that the CPU has the features of the level, from which the vectors are made.
#[derive(Clone, Copy)]
struct Avx512(());

/// The mask of the first `len` lanes of 64.
const fn lanes(len: usize) -> u64 {
    if len >= 64 { u64::MAX } else { (1 << len) - 1 }
}

/// The lanes of the next block that the `%` lanes `percents` of a block need to be digits: lane 0 for a `%` in lane 62,
/// lanes 0 and 1 for a `%` in lane 63.
const fn owed(percents: u64) -> u64 {
    let last = percents >> 63;
    (percents >> 62 & 1) | last | last << 1
}

#[expect(clippy::unused_self, reason = "the token is the proof of the CPU's features, on which every method relies")]
impl Avx512 {
    with_features! {
        /// The proof, made in a function compiled with the features.
        #[inline]
        const fn new() -> Avx512 {
            Avx512(())
        }
    }

    /// The first 64 bytes of `bytes`, with zeros in the lanes past its end; nothing past the slice is read.
    #[inline(always)]
    fn load(self, bytes: &[u8]) -> Zmm {
        #[expect(unsafe_code, reason = "a vector load reads through a pointer")]
        // SAFETY: an `Avx512` value exists only where the CPU has AVX-512 BW. Whole blocks read 64 bytes of the slice;
        // a shorter slice is read by a masked load whose mask enables only the lanes inside it, and AVX-512 suppresses
        // faults on the lanes it disables. Neither load needs alignment.
        let vector = unsafe {
            match bytes.first_chunk::<64>() {
                Some(block) => _mm512_loadu_si512(block.as_ptr().cast()),
                None => _mm512_maskz_loadu_epi8(lanes(bytes.len()), bytes.as_ptr().cast()),
            }
        };
        Zmm(vector)
    }

    /// `byte` in every lane.
    #[inline(always)]
    fn splat(self, byte: u8) -> Zmm {
        Zmm(vector_op!(_mm512_set1_epi8(byte.cast_signed())))
    }

    /// The lanes of `v` equal to `byte`.
    #[inline(always)]
    fn equal(self, v: Zmm, byte: u8) -> u64 {
        vector_op!(_mm512_cmpeq_epi8_mask(v.0, self.splat(byte).0))
    }

    /// The lanes of `v` that hold an ASCII hex digit: `x - '0' <= 9`, or `(x | 0x20) - 'a' <= 5`, unsigned.
    #[inline(always)]
    fn hex(self, v: Zmm) -> u64 {
        vector_op!({
            let digits = _mm512_sub_epi8(v.0, self.splat(b'0').0);
            let letters = _mm512_sub_epi8(_mm512_or_si512(v.0, self.splat(0x20).0), self.splat(b'a').0);
            _mm512_cmple_epu8_mask(digits, self.splat(9).0) | _mm512_cmple_epu8_mask(letters, self.splat(5).0)
        })
    }

    /// The value of each lane of `v` that holds a hex digit: its low nibble, plus 9 for a letter (bit 6 set). Other
    /// lanes give a value of at most 24.
    #[inline(always)]
    fn hex_value(self, v: Zmm) -> Zmm {
        Zmm(vector_op!({
            let letters = _mm512_test_epi8_mask(v.0, self.splat(0x40).0);
            _mm512_add_epi8(_mm512_and_si512(v.0, self.splat(0x0F).0), _mm512_maskz_mov_epi8(letters, self.splat(9).0))
        }))
    }

    /// `high << 4 | low` in every lane. A lane's `high << 4` crosses into the next lane only when its high value
    /// exceeds 15, and the lane before an escape holds the value of the escape's `%`, which is 5.
    #[inline(always)]
    fn pack(self, high: Zmm, low: Zmm) -> Zmm {
        Zmm(vector_op!(_mm512_or_si512(_mm512_slli_epi16::<4>(high.0), low.0)))
    }

    /// The lanes of `yes` that `mask` marks and the lanes of `no` elsewhere.
    #[inline(always)]
    fn blend(self, mask: u64, no: Zmm, yes: Zmm) -> Zmm {
        Zmm(vector_op!(_mm512_mask_blend_epi8(mask, no.0, yes.0)))
    }

    /// `v` with the lanes `mask` marks set to `byte`.
    #[inline(always)]
    fn set(self, v: Zmm, mask: u64, byte: u8) -> Zmm {
        Zmm(vector_op!(_mm512_mask_mov_epi8(v.0, mask, self.splat(byte).0)))
    }

    /// The lanes `keep` marks, moved together at the start of a register, and zeros after them.
    #[inline(always)]
    fn compress(self, keep: u64, v: Zmm) -> Zmm {
        Zmm(vector_op!(_mm512_maskz_compress_epi8(keep, v.0)))
    }

    /// Writes all 64 lanes of `v` to `out`.
    #[inline(always)]
    fn store(self, v: Zmm, out: &mut [u8; 64]) {
        #[expect(unsafe_code, reason = "a vector store writes through a pointer")]
        // SAFETY: an `Avx512` value exists only where the CPU has AVX-512 F, `out` is 64 writable bytes, and
        // `_mm512_storeu_si512` needs no alignment.
        unsafe {
            _mm512_storeu_si512(out.as_mut_ptr().cast(), v.0);
        }
    }

    /// The lanes of `v` that a class passes: an ASCII byte by the bit its low six bits pick in `low`, or in `upper`
    /// when its bit 6 is set, which the bit shuffle reads from the class's bitmap as it is; a non-ASCII byte as `high`
    /// says.
    #[inline(always)]
    fn kept(self, v: Zmm, ascii: AsciiBits, high: HighBytes) -> u64 {
        let [low, upper] = ascii.words();
        vector_op!({
            let upper_half = _mm512_test_epi8_mask(v.0, self.splat(0x40).0);
            let non_ascii = _mm512_movepi8_mask(v.0);
            let ascii = _mm512_bitshuffle_epi64_mask(_mm512_set1_epi64(low.cast_signed()), v.0) & !upper_half
                | _mm512_bitshuffle_epi64_mask(_mm512_set1_epi64(upper.cast_signed()), v.0) & upper_half;
            match high {
                HighBytes::Stop => ascii & !non_ascii,
                HighBytes::Pass => ascii | non_ascii,
            }
        })
    }

    /// The first sixteen lanes of `v` in all four of its 128-bit blocks.
    #[inline(always)]
    fn broadcast(self, v: Zmm) -> Zmm {
        Zmm(vector_op!(_mm512_shuffle_i32x4::<0>(v.0, v.0)))
    }

    /// The lanes of `table` that the lanes of `index` pick, by their low six bits.
    #[inline(always)]
    fn permute(self, index: Zmm, table: Zmm) -> Zmm {
        Zmm(vector_op!(_mm512_permutexvar_epi8(index.0, table.0)))
    }

    /// The high and the low nibble of every lane.
    #[inline(always)]
    fn nibbles(self, v: Zmm) -> (Zmm, Zmm) {
        let low = self.splat(0x0F);
        vector_op!((Zmm(_mm512_and_si512(_mm512_srli_epi16::<4>(v.0), low.0)), Zmm(_mm512_and_si512(v.0, low.0)),))
    }

    /// `v` with `byte` added to the lanes `mask` marks.
    #[inline(always)]
    fn add(self, v: Zmm, mask: u64, byte: u8) -> Zmm {
        Zmm(vector_op!(_mm512_mask_add_epi8(v.0, mask, v.0, self.splat(byte).0)))
    }

    /// The bits of `bits` deposited, in order, at the set bits of `mask`.
    #[inline(always)]
    fn deposit(self, bits: u64, mask: u64) -> u64 {
        vector_op!(_pdep_u64(bits, mask))
    }

    /// Writes the first `len` lanes of `v` to the start of `out`, and nothing past them; `len` is at most 64 and at
    /// most the length of `out`.
    #[inline(always)]
    fn store_first(self, v: Zmm, len: usize, out: &mut [u8]) {
        let len = len.min(out.len());
        #[expect(unsafe_code, reason = "a vector store writes through a pointer")]
        // SAFETY: an `Avx512` value exists only where the CPU has AVX-512 BW, and the mask enables only the first `len`
        // lanes, all of which lie in `out`, the length of which bounds `len`; disabled lanes are neither written nor
        // fault.
        unsafe {
            _mm512_mask_storeu_epi8(out.as_mut_ptr().cast(), lanes(len), v.0);
        }
    }
}

/// Checks that every `%` of `bytes` is followed by two hex digits. The error is the position of the first `%` that is
/// not.
///
/// The masks of a 64-byte block are `P`, the `%` lanes, and `X`, the hex digits; `(P << 1 | P << 2) & !X`, with the
/// digits owed by the last two lanes carried into the next block, are faults. The last block is a masked load whose
/// lanes past the input are zeros, no `%` and no digit, so an escape cut by the end of the input is a fault, and input
/// shorter than a block takes the same one step.
#[inline(always)]
fn validate(token: Avx512, bytes: &[u8]) -> Result<(), usize> {
    let mut at = 0;
    // The lanes at the start of the next block that a `%` of this one needs to be digits.
    let mut carry = 0u64;
    while at < bytes.len() || carry != 0 {
        let v = token.load(bytes.get(at..).unwrap_or_default());
        let percents = token.equal(v, b'%');
        if percents | carry != 0 {
            let faults = (percents << 1 | percents << 2 | carry) & !token.hex(v);
            if faults != 0 {
                let digit = at + faults.trailing_zeros() as usize;
                // The fault is the first digit of the `%` before it, or the second of the `%` two before.
                return Err(if digit >= 2 && bytes.get(digit - 2) == Some(&b'%') {
                    digit - 2
                } else {
                    digit - 1
                });
            }
        }
        carry = owed(percents);
        at += 64;
    }
    Ok(())
}

/// What one block of [`decode_block`] gives.
struct Block {
    /// The decoded lanes moved together at the start.
    out: Zmm,
    /// How many of them there are.
    len: usize,
    /// The lanes of the next block that hold digits of an escape in this one.
    carry: u64,
    /// In a strict mode, the lanes holding a `%` that starts no escape.
    faults: u64,
    /// The lanes that decoding changes: those of an escape's `%`, and of a `+` that becomes a space.
    changed: u64,
}

/// The 64 bytes of `src` from `at`, with zeros past its end.
///
/// A function rather than a closure, since a closure is not always inlined into the function compiled with the vector
/// feature, and every intrinsic in it then stays a call.
#[inline(always)]
fn view(token: Avx512, src: &[u8], at: usize) -> Zmm {
    token.load(src.get(at..).unwrap_or_default())
}

/// Decodes the block of `src` from `at`, at most 64 bytes, as the mode `M` says: the views from `at`, one byte on and
/// two bytes on put each escape's digits in the lane of its `%`, which takes their octet; the lanes of the digits, and
/// those `carry` marks as digits of an escape in the block before, are dropped by one compress. Lanes past the input are
/// zeros, which no mode takes for a `%`, a `+` or a digit.
#[inline(always)]
fn decode_block<M: Mode>(token: Avx512, src: &[u8], at: usize, carry: u64) -> Block {
    let (v, second, third) = (view(token, src, at), view(token, src, at + 1), view(token, src, at + 2));
    let present = lanes(src.len().saturating_sub(at));
    let percents = token.equal(v, b'%');
    let escapes = if M::CHECKS {
        percents & token.hex(second) & token.hex(third)
    } else {
        percents
    };
    let faults = if M::STRICT { percents & !escapes } else { 0 };
    let pluses = if M::PLUS { token.equal(v, b'+') } else { 0 };
    let literals = if M::PLUS { token.set(v, pluses, b' ') } else { v };
    let octets = token.pack(token.hex_value(second), token.hex_value(third));
    let decoded = token.blend(escapes, literals, octets);
    let keep = !(escapes << 1 | escapes << 2 | carry) & present;
    Block {
        out: token.compress(keep, decoded),
        len: keep.count_ones() as usize,
        carry: owed(escapes),
        faults: faults & present,
        changed: escapes | pluses,
    }
}

/// Decodes the input of `finish`, shorter than 64 bytes, in one block as the mode `M` says.
#[inline(always)]
fn decode_small<M: Mode, F: Stored>(token: Avx512, finish: F) -> F::Answer {
    let block = decode_block::<M>(token, finish.src(), 0, 0);
    if M::STRICT && block.faults != 0 {
        return finish.fault(block.faults.trailing_zeros() as usize);
    }
    if block.changed == 0 {
        return finish.unchanged();
    }
    let mut out = [0u8; 64];
    token.store(block.out, &mut out);
    finish.output(&out, block.len)
}

/// Decodes `src`, which starts outside every escape, into `out` as the mode `M` says, 64 bytes at a time by
/// [`decode_block`]. A block is stored whole where the input that follows it gives 64 more bytes of output at least, and
/// only its own bytes from there, so that nothing past the output is written and a slice of the exact length suffices.
#[inline(always)]
fn decode<M: Mode>(token: Avx512, src: &[u8], out: &mut [u8]) -> Filled {
    let mut written = 0;
    let mut at = 0;
    let mut carry = 0u64;
    while at < src.len() {
        let block = decode_block::<M>(token, src, at, carry);
        if M::STRICT && block.faults != 0 {
            return Ok(Err(at + block.faults.trailing_zeros() as usize));
        }
        let room = out.get_mut(written..).unwrap_or_default();
        if room.len() < block.len {
            return Err(NoRoom);
        }
        match room.first_chunk_mut::<64>() {
            Some(room) if src.len() - at >= 64 + 3 * 64 + 2 => token.store(block.out, room),
            Some(_) | None => token.store_first(block.out, block.len, room),
        }
        written += block.len;
        carry = block.carry;
        at += 64;
    }
    Ok(Ok(written))
}

/// Bit `3i` set for every lane `i` of sixteen: the first output lane of each input byte, three lanes apart.
const FIRSTS: u64 = 0x0000_2492_4924_9249;

/// The source lane of every output lane of sixteen escaped bytes, three lanes per byte: the byte as copied (lane `i`),
/// its high digit (`16 + i`) and its low digit (`32 + i`). The first lane of an escaped byte becomes `48 + i`, the `%`.
static SPELL: [u8; 64] = [
    0, 16, 32, 1, 17, 33, 2, 18, 34, 3, 19, 35, 4, 20, 36, 5, 21, 37, 6, 22, 38, 7, 23, 39, 8, 24, 40, 9, 25, 41, 10, 26, 42, 11, 27, 43, 12, 28, 44, 13, 29,
    45, 14, 30, 46, 15, 31, 47, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// The constants of escaping, built once per call and kept in registers.
#[derive(Clone, Copy)]
struct Spelled {
    /// Whether a space becomes `+`.
    plus: bool,
    /// The sixteen hex digits of the case, in the first sixteen lanes.
    digits: Zmm,
    /// [`SPELL`].
    spell: Zmm,
}

impl Spelled {
    /// The constants for `spelling`: the digits are the table of the sixteen-lane kernels.
    #[inline(always)]
    fn new(token: Avx512, spelling: Spelling) -> Spelled {
        Spelled {
            plus: spelling.plus,
            digits: token.load(hex_digits(spelling.case)),
            spell: token.load(&SPELL),
        }
    }
}

/// The bytes of `src`, shorter than 64 bytes, that the class of the ASCII bytes `ascii` and the treatment `high` of
/// non-ASCII bytes does not pass, as one bit each: one masked load and one class test.
#[inline(always)]
fn stops(token: Avx512, src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    !token.kept(token.load(src), ascii, high) & lanes(src.len())
}

/// Escapes the bytes of `chunk`, at most sixteen, that `stops` marks into the start of `out`, writing only the output's
/// own bytes, and returns its length.
///
/// One permute spells the output from a source of four 16-lane blocks, the bytes as copied (a space flipped to `+`
/// where a space becomes `+`), their high digits, their low digits and `%`. Its indices are [`SPELL`], with `48` added
/// to the first lane of every escaped byte, compressed to the lanes of the output: the first lane of every byte, and
/// the two digit lanes of the escaped ones, whose mask the bit deposit spreads from the escaped bytes. No table depends
/// on the escapes, and a chunk costs the same whatever it holds.
#[inline(always)]
fn expand(token: Avx512, chunk: &[u8], stops: u64, spelled: Spelled, out: &mut [u8]) -> usize {
    let v = token.broadcast(token.load(chunk));
    let present = lanes(chunk.len());
    let spaces = if spelled.plus { token.equal(v, b' ') } else { 0 };
    let escaped = stops & !spaces & present;
    let copied = token.set(v, spaces, b'+');
    let (high, low_nibbles) = token.nibbles(v);
    let source = token.set(
        token.blend(
            0x0000_FFFF_0000_0000,
            token.blend(0x0000_0000_FFFF_0000, copied, token.permute(high, spelled.digits)),
            token.permute(low_nibbles, spelled.digits),
        ),
        0xFFFF_0000_0000_0000,
        b'%',
    );
    let escaped_firsts = token.deposit(escaped, FIRSTS);
    let output = token.deposit(present, FIRSTS) | escaped_firsts << 1 | escaped_firsts << 2;
    let index = token.compress(output, token.add(spelled.spell, escaped_firsts, 48));
    let written = chunk.len() + 2 * escaped.count_ones() as usize;
    token.store_first(token.permute(index, source), written, out);
    written
}

/// Escapes `src` into `out` sixteen bytes at a time, as `escapes` says, and returns how many bytes it read and wrote.
/// It stops when fewer than 48 bytes of `out` are left, and after [`RUN`] chunks in a row whose output is as long as
/// they are, as the sixteen-lane kernels do, so that the caller copies the rest of that run. The last chunk is a masked
/// load, so input of every length is read.
#[inline(always)]
fn encode(token: Avx512, src: &[u8], escapes: &Escapes, out: &mut [u8]) -> (usize, usize) {
    let class = escapes.class();
    let spelled = Spelled::new(token, escapes.spelling());
    let mut at = 0;
    let mut written = 0;
    let mut clean = 0;
    for chunk in src.chunks(16) {
        let Some(room) = out.get_mut(written..).filter(|room| room.len() >= 48) else {
            break;
        };
        let wrote = expand(token, chunk, stops(token, chunk, class.ascii(), class.high()), spelled, room);
        written += wrote;
        at += chunk.len();
        clean = hint::select_unpredictable(wrote == chunk.len(), clean + 1, 0);
        if clean >= RUN {
            break;
        }
    }
    (at, written)
}

/// Escapes the bytes of `src`, shorter than 64 bytes, that `stops` marks, as `spelling` says, into `out` in up to four
/// chunks, and returns the length of the output.
#[inline(always)]
fn escape_small(token: Avx512, src: &[u8], mut stops: u64, spelling: Spelling, out: &mut [u8]) -> usize {
    let spelled = Spelled::new(token, spelling);
    let mut written = 0;
    for chunk in src.chunks(16) {
        written += expand(token, chunk, stops, spelled, out.get_mut(written..).unwrap_or_default());
        stops >>= 16;
    }
    written
}

/// The position of the first byte of `hay` that `class` does not pass, or the length of `hay`: 64 bytes per test, the
/// last a masked load, so input of every length is one loop.
#[inline(always)]
fn find_stop(token: Avx512, hay: &[u8], class: &ScanClass) -> usize {
    let high = class.high();
    let mut at = 0;
    while let Some(rest) = hay.get(at..).filter(|rest| !rest.is_empty()) {
        let stops = !token.kept(token.load(rest), class.ascii(), high) & lanes(rest.len());
        if stops != 0 {
            return at + stops.trailing_zeros() as usize;
        }
        at += 64;
    }
    hay.len()
}

/// The number of bytes of `hay` that `class` does not pass.
#[inline(always)]
fn count_stops(token: Avx512, hay: &[u8], class: &ScanClass) -> usize {
    let high = class.high();
    let mut count = 0;
    let mut at = 0;
    while let Some(rest) = hay.get(at..).filter(|rest| !rest.is_empty()) {
        count += (!token.kept(token.load(rest), class.ascii(), high) & lanes(rest.len())).count_ones() as usize;
        at += 64;
    }
    count
}
