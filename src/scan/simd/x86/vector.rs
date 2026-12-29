//! The x86 vector types: sixteen bytes with SSE2, which every x86-64 CPU has, the same with the SSSE3 shuffle, and
//! thirty-two bytes with AVX2.
#![expect(
    clippy::inline_always,
    reason = "vector methods must inline into the functions compiled with SSE2, SSSE3 or AVX2"
)]

use crate::{
    HexCase,
    scan::{
        AsciiBits,
        HighBytes,
        simd::{
            encoder::hex_digits,
            stops::kept,
            tables::{EIGHTS, FOURS, PAIRS_OF_FOURS, compaction_of, eight_len, four_len, kept_of},
            vector::{BIT, Compact, DecodeLanes, Expand, Lookup, Vector, Words},
            wide::Wide,
            x86::baseline::class::Marks,
        },
    },
};
// The two architectures name the same intrinsics, so one list serves both.
use arch::{
    __m128i,
    __m256i,
    _mm_add_epi8,
    _mm_add_epi64,
    _mm_adds_epu8,
    _mm_alignr_epi8,
    _mm_and_si128,
    _mm_andnot_si128,
    _mm_cmpeq_epi8,
    _mm_cmpgt_epi8,
    _mm_cmplt_epi8,
    _mm_cvtsi128_si32,
    _mm_extract_epi16,
    _mm_loadu_si128,
    _mm_min_epu8,
    _mm_movemask_epi8,
    _mm_or_si128,
    _mm_packus_epi16,
    _mm_sad_epu8,
    _mm_set_epi32,
    _mm_set_epi64x,
    _mm_set1_epi8,
    _mm_set1_epi64x,
    _mm_setzero_si128,
    _mm_shuffle_epi8,
    _mm_shuffle_epi32,
    _mm_slli_epi16,
    _mm_srli_epi16,
    _mm_srli_epi64,
    _mm_storel_epi64,
    _mm_storeu_si128,
    _mm_sub_epi8,
    _mm_subs_epu8,
    _mm_unpackhi_epi8,
    _mm_unpackhi_epi16,
    _mm_unpackhi_epi32,
    _mm_unpackhi_epi64,
    _mm_unpacklo_epi8,
    _mm_unpacklo_epi16,
    _mm_unpacklo_epi32,
    _mm_unpacklo_epi64,
    _mm_xor_si128,
    _mm256_add_epi8,
    _mm256_adds_epu8,
    _mm256_alignr_epi8,
    _mm256_and_si256,
    _mm256_andnot_si256,
    _mm256_blendv_epi8,
    _mm256_broadcastsi128_si256,
    _mm256_castsi128_si256,
    _mm256_castsi256_si128,
    _mm256_cmpeq_epi8,
    _mm256_cmpgt_epi8,
    _mm256_extracti128_si256,
    _mm256_inserti128_si256,
    _mm256_loadu_si256,
    _mm256_maddubs_epi16,
    _mm256_min_epu8,
    _mm256_movemask_epi8,
    _mm256_or_si256,
    _mm256_permute2x128_si256,
    _mm256_permute4x64_epi64,
    _mm256_permutevar8x32_epi32,
    _mm256_sad_epu8,
    _mm256_set_epi64x,
    _mm256_set1_epi8,
    _mm256_set1_epi16,
    _mm256_setr_epi32,
    _mm256_setzero_si256,
    _mm256_shuffle_epi8,
    _mm256_slli_epi16,
    _mm256_srli_epi16,
    _mm256_storeu_si256,
    _mm256_sub_epi8,
    _mm256_subs_epu8,
    _mm256_unpackhi_epi8,
    _mm256_unpackhi_epi32,
    _mm256_unpackhi_epi64,
    _mm256_unpacklo_epi8,
    _mm256_unpacklo_epi32,
    _mm256_unpacklo_epi64,
    _mm256_xor_si256,
};
#[cfg(target_arch = "x86")]
use core::arch::x86 as arch;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64 as arch;
use core::{arch::asm, marker::PhantomData};

/// `byte` as the `i8` the intrinsics take.
const fn signed(byte: u8) -> i8 {
    byte.cast_signed()
}

/// SSE2 without the shuffle.
#[derive(Clone, Copy)]
pub(crate) enum Baseline {}

/// SSE2 with the SSSE3 shuffle.
#[derive(Clone, Copy)]
pub(crate) enum Shuffle {}

/// Sixteen bytes in an SSE register, with the instructions `L` names.
#[derive(Clone, Copy)]
pub(crate) struct Sse<L>(__m128i, PhantomData<L>);

impl Sse<Baseline> {
    /// A vector of zeros, the token the kernels start from.
    #[target_feature(enable = "sse2")]
    #[inline]
    pub(crate) fn new() -> Sse<Baseline> {
        Sse(_mm_setzero_si128(), PhantomData)
    }
}

impl Sse<Shuffle> {
    /// A vector of zeros, the token the kernels start from.
    #[target_feature(enable = "ssse3")]
    #[inline]
    pub(crate) fn new() -> Sse<Shuffle> {
        Sse(_mm_setzero_si128(), PhantomData)
    }
}

impl Sse<Baseline> {
    /// `0xFF` where the lane is an ASCII letter or digit.
    #[inline(always)]
    pub(super) fn alphanumeric(self) -> Sse<Baseline> {
        // Each range moves to the top of the signed bytes, where one compare tells it from every other byte.
        Sse(
            vector_op!({
                let digits = _mm_add_epi8(self.0, _mm_set1_epi8(signed(0x7F - b'9')));
                let letters = _mm_add_epi8(_mm_or_si128(self.0, _mm_set1_epi8(0x20)), _mm_set1_epi8(signed(0x7F - b'z')));
                _mm_or_si128(
                    _mm_cmpgt_epi8(digits, _mm_set1_epi8(0x7F - 10)),
                    _mm_cmpgt_epi8(letters, _mm_set1_epi8(0x7F - 26)),
                )
            }),
            PhantomData,
        )
    }

    /// `0xFF` where the lane is an ASCII letter or digit, or one of the `-`, `.`, `_` and `~` that `marks` finds.
    #[inline(always)]
    pub(super) fn usual(self, marks: &Marks) -> Sse<Baseline> {
        let dots = Sse(
            vector_op!(_mm_cmpgt_epi8(
                _mm_add_epi8(self.0, _mm_set1_epi8(signed(0x7F - b'.'))),
                self.load(&marks.below_dots).0
            )),
            PhantomData,
        );
        let lines = self.eq(self.load(&marks.underscore)).or(self.eq(self.load(&marks.tilde)));
        self.alphanumeric().or(dots).or(lines)
    }

    /// `0xFF` where the lane lies in a range that `shift`, added to it, moves to the top of the signed bytes, where
    /// `below` is the byte below it.
    #[inline(always)]
    pub(super) fn in_range(self, shift: Sse<Baseline>, below: Sse<Baseline>) -> Sse<Baseline> {
        Sse(vector_op!(_mm_cmpgt_epi8(_mm_add_epi8(self.0, shift.0), below.0)), PhantomData)
    }

    /// Writes the escapes of the lanes with hex digits in `case`: those of each four lanes from their one of `places`
    /// after `out` on, in this order. The escapes of four lanes are twelve bytes, and it writes two more.
    ///
    /// # Safety
    ///
    /// Fourteen bytes from each place on are writable.
    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    pub(super) unsafe fn spell_all(self, case: HexCase, places: [usize; 4], out: *mut u8) {
        let letter = match case {
            HexCase::Upper => b'A' - b'9' - 1,
            HexCase::Lower => b'a' - b'9' - 1,
        };
        let fours = vector_op!({
            let nibble = _mm_set1_epi8(0x0F);
            let (nine, zero_digit) = (_mm_set1_epi8(9), _mm_set1_epi8(signed(b'0')));
            let letters = _mm_set1_epi8(signed(letter));
            let (high, low) = (_mm_and_si128(_mm_srli_epi16::<4>(self.0), nibble), _mm_and_si128(self.0, nibble));
            let high = _mm_add_epi8(_mm_add_epi8(high, zero_digit), _mm_and_si128(_mm_cmpgt_epi8(high, nine), letters));
            let low = _mm_add_epi8(_mm_add_epi8(low, zero_digit), _mm_and_si128(_mm_cmpgt_epi8(low, nine), letters));
            // Four bytes for each lane: `%`, its digits and a zero.
            let percent = _mm_set1_epi8(signed(b'%'));
            let zero = _mm_setzero_si128();
            let (front, back) = (_mm_unpacklo_epi8(percent, high), _mm_unpackhi_epi8(percent, high));
            let (front_low, back_low) = (_mm_unpacklo_epi8(low, zero), _mm_unpackhi_epi8(low, zero));
            [
                _mm_unpacklo_epi16(front, front_low),
                _mm_unpackhi_epi16(front, front_low),
                _mm_unpacklo_epi16(back, back_low),
                _mm_unpackhi_epi16(back, back_low),
            ]
        });
        for (four, place) in fours.into_iter().zip(places) {
            // The second lane of each half moves down over the zero of the first.
            let joined = vector_op!(_mm_or_si128(
                _mm_and_si128(four, _mm_set1_epi64x(0x00FF_FFFF)),
                _mm_and_si128(_mm_srli_epi64::<8>(four), _mm_set1_epi64x(0xFFFF_FF00_0000)),
            ));
            // SAFETY: an `Sse` value exists only where the CPU has SSE2, and the caller has fourteen writable bytes
            // from here on, of which these are the first eight.
            unsafe {
                _mm_storel_epi64(out.add(place).cast(), joined);
            }
            // SAFETY: as above, the last eight.
            unsafe {
                _mm_storel_epi64(out.add(place + 6).cast(), _mm_unpackhi_epi64(joined, joined));
            }
        }
    }

    /// The bytes of `word` in lanes 0 to 7, and zeros in the others.
    #[inline(always)]
    pub(super) fn word(self, word: u64) -> Sse<Baseline> {
        self.words(word, 0)
    }

    /// A space in each lane that holds a `+`, and the other lanes as they are.
    #[inline(always)]
    pub(super) fn with_spaces(self) -> Sse<Baseline> {
        Sse(
            vector_op!({
                let pluses = _mm_cmpeq_epi8(self.0, _mm_set1_epi8(signed(b'+')));
                _mm_xor_si128(self.0, _mm_and_si128(pluses, _mm_set1_epi8(signed(b'+' ^ b' '))))
            }),
            PhantomData,
        )
    }

    /// Writes the lanes to `first` and to `second`.
    ///
    /// # Safety
    ///
    /// Sixteen bytes from each on are writable.
    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    pub(super) unsafe fn store_both(self, first: *mut u8, second: *mut u8) {
        // SAFETY: an `Sse` value exists only where the CPU has SSE2, the caller has sixteen writable bytes from `first`
        // on, and the store needs no alignment.
        unsafe {
            _mm_storeu_si128(first.cast(), self.0);
        }
        // SAFETY: as above, from `second` on.
        unsafe {
            _mm_storeu_si128(second.cast(), self.0);
        }
    }

    /// Writes the first `half` lanes, eight or four, to `out`, and the `half` after them `place` bytes further on.
    ///
    /// # Safety
    ///
    /// `half` bytes are writable from both on.
    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    pub(super) unsafe fn store_halves(self, half: usize, place: usize, out: *mut u8) {
        if half == 8 {
            // SAFETY: an `Sse` value exists only where the CPU has SSE2, and the caller has eight writable bytes here.
            unsafe {
                _mm_storel_epi64(out.cast(), self.0);
            }
            // SAFETY: as above.
            unsafe {
                _mm_storel_epi64(out.add(place).cast(), _mm_unpackhi_epi64(self.0, self.0));
            }
        } else {
            let (first, second) = vector_op!((_mm_cvtsi128_si32(self.0), _mm_cvtsi128_si32(_mm_srli_epi64::<32>(self.0))));
            // SAFETY: the caller has four writable bytes here, and the write needs no alignment.
            unsafe {
                out.cast::<i32>().write_unaligned(first);
            }
            // SAFETY: as above.
            unsafe {
                out.add(place).cast::<i32>().write_unaligned(second);
            }
        }
    }
}

impl<L: Copy> Vector for Sse<L> {
    const LANES: usize = 16;
    const FULL: u64 = 0xFFFF;
    type Chunk = [u8; 16];

    #[inline(always)]
    fn split(bytes: &[u8]) -> (&[[u8; 16]], &[u8]) {
        bytes.as_chunks()
    }

    #[inline(always)]
    fn last(bytes: &[u8]) -> Option<&[u8; 16]> {
        bytes.last_chunk()
    }

    #[inline(always)]
    fn load(self, chunk: &[u8; 16]) -> Sse<L> {
        #[expect(unsafe_code, reason = "a vector load reads through a pointer")]
        // SAFETY: an `Sse` value exists only where the CPU has SSE2 and the level it names, the chunk is sixteen
        // readable bytes, and `_mm_loadu_si128` needs no alignment.
        let vector = unsafe { _mm_loadu_si128(chunk.as_ptr().cast()) };
        Sse(vector, PhantomData)
    }

    #[inline(always)]
    fn splat(self, byte: u8) -> Sse<L> {
        Sse(vector_op!(_mm_set1_epi8(signed(byte))), PhantomData)
    }

    #[inline(always)]
    fn eq(self, other: Sse<L>) -> Sse<L> {
        Sse(vector_op!(_mm_cmpeq_epi8(self.0, other.0)), PhantomData)
    }

    #[inline(always)]
    fn or(self, other: Sse<L>) -> Sse<L> {
        Sse(vector_op!(_mm_or_si128(self.0, other.0)), PhantomData)
    }

    #[inline(always)]
    fn and(self, other: Sse<L>) -> Sse<L> {
        Sse(vector_op!(_mm_and_si128(self.0, other.0)), PhantomData)
    }

    #[inline(always)]
    fn hex(self) -> Sse<L> {
        // `x <= max` for unsigned bytes is `min(x, max) == x`.
        Sse(
            vector_op!({
                let digits = _mm_sub_epi8(self.0, _mm_set1_epi8(signed(b'0')));
                let digit = _mm_cmpeq_epi8(_mm_min_epu8(digits, _mm_set1_epi8(9)), digits);
                let letters = _mm_sub_epi8(_mm_or_si128(self.0, _mm_set1_epi8(0x20)), _mm_set1_epi8(signed(b'a')));
                let letter = _mm_cmpeq_epi8(_mm_min_epu8(letters, _mm_set1_epi8(5)), letters);
                _mm_or_si128(digit, letter)
            }),
            PhantomData,
        )
    }

    #[inline(always)]
    fn opaque(self) -> Sse<L> {
        // Miri runs no `asm!`.
        if cfg!(miri) {
            return self;
        }
        let lanes: __m128i;
        #[expect(unsafe_code, reason = "an empty `asm!` whose result the compiler knows nothing of")]
        // SAFETY: it has no instruction, and gives the register back as it got it.
        unsafe {
            asm!("/* {0} */", inlateout(xmm_reg) self.0 => lanes, options(pure, nomem, nostack, preserves_flags));
        }
        Sse(lanes, PhantomData)
    }

    #[inline(always)]
    fn mask(self) -> u64 {
        u64::from(vector_op!(_mm_movemask_epi8(self.0)).cast_unsigned())
    }
}

impl Lookup for Sse<Shuffle> {
    #[inline(always)]
    fn tables(self, ascii: AsciiBits) -> (Sse<Shuffle>, Sse<Shuffle>) {
        let [low, high] = ascii.words();
        (self.words(low, high), self.load(&BIT))
    }

    #[inline(always)]
    fn keep(self, bitmap: Sse<Shuffle>, bit: Sse<Shuffle>) -> Sse<Shuffle> {
        // The 16-bit shift brings bits of the next lane into bits 5 to 7, which the mask clears; a non-ASCII byte then
        // indexes some entry of the bitmap, but its own bit 7 makes its `BIT` lookup zero.
        Sse(
            vector_op!({
                let index = _mm_and_si128(_mm_srli_epi16::<3>(self.0), _mm_set1_epi8(0x0F));
                let bytes = _mm_shuffle_epi8(bitmap.0, index);
                let bits = _mm_shuffle_epi8(bit.0, self.0);
                let none = _mm_cmpeq_epi8(_mm_and_si128(bytes, bits), _mm_setzero_si128());
                _mm_xor_si128(none, _mm_set1_epi8(-1))
            }),
            PhantomData,
        )
    }

    #[inline(always)]
    fn high(self) -> Sse<Shuffle> {
        Sse(vector_op!(_mm_cmplt_epi8(self.0, _mm_setzero_si128())), PhantomData)
    }

    #[inline(always)]
    fn less(self, other: Sse<Shuffle>) -> Sse<Shuffle> {
        Sse(vector_op!(_mm_sub_epi8(self.0, other.0)), PhantomData)
    }

    #[inline(always)]
    fn total(self) -> usize {
        // The sums of the two halves, each in the low sixteen bits of its half.
        let sums = vector_op!(_mm_sad_epu8(self.0, _mm_setzero_si128()));
        let (low, high) = vector_op!((_mm_extract_epi16::<0>(sums), _mm_extract_epi16::<4>(sums)));
        (low + high).unsigned_abs() as usize
    }
}

impl<L: Copy> Words for Sse<L> {
    #[inline(always)]
    fn words(self, low: u64, high: u64) -> Sse<L> {
        Sse(vector_op!(_mm_set_epi64x(high.cast_signed(), low.cast_signed())), PhantomData)
    }

    #[inline(always)]
    fn fours(self, [a, b, c, d]: [u32; 4]) -> Sse<L> {
        Sse(
            vector_op!(_mm_set_epi32(d.cast_signed(), c.cast_signed(), b.cast_signed(), a.cast_signed())),
            PhantomData,
        )
    }
}

impl Expand for Sse<Shuffle> {
    #[inline(always)]
    fn xor(self, other: Sse<Shuffle>) -> Sse<Shuffle> {
        Sse(vector_op!(_mm_xor_si128(self.0, other.0)), PhantomData)
    }

    #[inline(always)]
    fn digits(self, table: Sse<Shuffle>) -> (Sse<Shuffle>, Sse<Shuffle>) {
        vector_op!({
            let nibble = _mm_set1_epi8(0x0F);
            let high = _mm_shuffle_epi8(table.0, _mm_and_si128(_mm_srli_epi16::<4>(self.0), nibble));
            let low = _mm_shuffle_epi8(table.0, _mm_and_si128(self.0, nibble));
            (Sse(high, PhantomData), Sse(low, PhantomData))
        })
    }

    #[inline(always)]
    fn halves(self, other: Sse<Shuffle>) -> (Sse<Shuffle>, Sse<Shuffle>) {
        vector_op!((
            Sse(_mm_unpacklo_epi64(self.0, other.0), PhantomData),
            Sse(_mm_unpackhi_epi64(self.0, other.0), PhantomData)
        ))
    }

    #[inline(always)]
    fn pick(self, index: Sse<Shuffle>) -> Sse<Shuffle> {
        Sse(vector_op!(_mm_shuffle_epi8(self.0, index.0)), PhantomData)
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn store_at(self, out: *mut u8) {
        // SAFETY: an `Sse<Shuffle>` value exists only where the CPU has SSSE3, the caller has sixteen writable bytes
        // from `out` on, and `_mm_storeu_si128` needs no alignment.
        unsafe {
            _mm_storeu_si128(out.cast(), self.0);
        }
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn spell(self, digits: Sse<Shuffle>, kept: u64, out: *mut u8) -> usize {
        // For every four bytes one vector with all that their output is made of: the bytes, their high digits, their
        // low digits and `%`. One shuffle then spells them, where a source of 32 bytes for eight bytes takes four.
        let (high, low) = self.digits(digits);
        let fours = vector_op!({
            let percent = _mm_set1_epi8(signed(b'%'));
            let (front, back) = (_mm_unpacklo_epi32(self.0, high.0), _mm_unpackhi_epi32(self.0, high.0));
            let (front_low, back_low) = (_mm_unpacklo_epi32(low.0, percent), _mm_unpackhi_epi32(low.0, percent));
            [
                Sse(_mm_unpacklo_epi64(front, front_low), PhantomData),
                Sse(_mm_unpackhi_epi64(front, front_low), PhantomData),
                Sse(_mm_unpacklo_epi64(back, back_low), PhantomData),
                Sse(_mm_unpackhi_epi64(back, back_low), PhantomData),
            ]
        });
        let [first, second, ..] = kept.to_le_bytes();
        let masks = [first & 0x0F, first >> 4, second & 0x0F, second >> 4];
        // SAFETY: the caller's promise is the same.
        unsafe { spell_fours(fours, masks, out) }
    }

    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    #[inline(always)]
    unsafe fn spell_kept(self, lanes: Sse<Shuffle>, digits: Sse<Shuffle>, kept: u64, out: *mut u8) -> usize {
        // An escaped byte is not needed itself, so its low digit takes its place, and one source holds all that eight
        // bytes spell but the `%`.
        let (front, back) = vector_op!({
            let nibble = _mm_set1_epi8(0x0F);
            let high = _mm_shuffle_epi8(digits.0, _mm_and_si128(_mm_srli_epi16::<4>(self.0), nibble));
            let low = _mm_shuffle_epi8(digits.0, _mm_or_si128(_mm_and_si128(self.0, nibble), lanes.0));
            let merged = _mm_or_si128(_mm_and_si128(self.0, lanes.0), low);
            (
                Sse(_mm_unpacklo_epi64(merged, high), PhantomData),
                Sse(_mm_unpackhi_epi64(merged, high), PhantomData),
            )
        });
        let [first, second, ..] = kept.to_le_bytes();
        // SAFETY: the caller has room for 32 bytes from where the output of the last eight lanes starts, which is no
        // earlier than here.
        let len = unsafe { spell_merged(front, first, out) };
        // SAFETY: the output of the last eight lanes starts here, and the caller has room for 32 bytes.
        let more = unsafe { spell_merged(back, second, out.add(len)) };
        len + more
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn spell_eight(self, digits: Sse<Shuffle>, kept: u8, out: *mut u8) -> usize {
        let (high, low) = self.digits(digits);
        let fours = vector_op!({
            let front = _mm_unpacklo_epi32(self.0, high.0);
            let front_low = _mm_unpacklo_epi32(low.0, _mm_set1_epi8(signed(b'%')));
            [
                Sse(_mm_unpacklo_epi64(front, front_low), PhantomData),
                Sse(_mm_unpackhi_epi64(front, front_low), PhantomData),
            ]
        });
        // SAFETY: the caller's promise is the same.
        unsafe { spell_fours(fours, [kept & 0x0F, kept >> 4], out) }
    }
}

/// The lanes of `index` that are `0xFF` as `%`, and those below 16 as zero.
#[inline(always)]
fn percents(index: Sse<Shuffle>) -> Sse<Shuffle> {
    Sse(vector_op!(_mm_subs_epu8(index.0, _mm_set1_epi8(signed(0xFF - b'%')))), PhantomData)
}

/// Writes the output of eight bytes to `out` and returns its length: the entry of [`EIGHTS`] for `kept`, the bytes that
/// stay, picks it from `merged`, each byte or its low digit and all high digits.
///
/// # Safety
///
/// The 32 bytes from `out` on are writable.
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
#[inline(always)]
unsafe fn spell_merged(merged: Sse<Shuffle>, kept: u8, out: *mut u8) -> usize {
    #[expect(clippy::indexing_slicing, reason = "a byte indexes one of the 256 entries")]
    let entry = &EIGHTS.0[usize::from(kept)];
    // First, as in [`spell_eight`].
    let len = eight_len(entry);
    let [front, back] = entry;
    let (front, back) = (merged.load(front), merged.load(back));
    // SAFETY: the caller has 32 writable bytes from `out` on.
    unsafe {
        merged.pick(front).or(percents(front)).store_at(out);
    }
    // SAFETY: as above.
    unsafe {
        merged.pick(back).or(percents(back)).store_at(out.add(16));
    }
    len
}

/// Writes the output of `N` groups of four bytes to `out` in order and returns its length. Each of `fours` holds four
/// bytes, their high digits, their low digits and `%`, and its mask marks the bytes that stay.
///
/// # Safety
///
/// The bytes from `out` on that the lanes before the last eight give, and 32 more, are writable.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
unsafe fn spell_fours<const N: usize>(fours: [Sse<Shuffle>; N], masks: [u8; N], out: *mut u8) -> usize {
    let mut len = 0;
    for (four, mask) in fours.into_iter().zip(masks) {
        #[expect(clippy::indexing_slicing, reason = "four bits index one of the sixteen entries")]
        let order = &FOURS.0[usize::from(mask & 0x0F)];
        // First, as in [`spell_eight`].
        let more = four_len(order);
        let spelled = four.pick(four.load(order));
        // SAFETY: the caller has room for 32 bytes from where the output of the last eight bytes starts. These four are
        // before those or among them, and in the latter case start at most twelve bytes further on.
        unsafe {
            spelled.store_at(out.add(len));
        }
        len += more;
    }
    len
}

impl DecodeLanes for Sse<Shuffle> {
    type Narrow = Sse<Shuffle>;

    #[inline(always)]
    fn narrow(self) -> Sse<Shuffle> {
        self
    }

    #[inline(always)]
    fn join(self, [narrow, _]: [Sse<Shuffle>; 2]) -> Sse<Shuffle> {
        narrow
    }

    #[inline(always)]
    fn sixteen(self, _k: usize) -> Sse<Shuffle> {
        self
    }

    #[inline(always)]
    fn hex_value(self) -> Sse<Shuffle> {
        Sse(
            vector_op!({
                // Whichever of the two ranges a digit is not in puts it far above the value the other gives.
                let decimal = _mm_sub_epi8(self.0, _mm_set1_epi8(signed(b'0')));
                let letter = _mm_sub_epi8(_mm_or_si128(self.0, _mm_set1_epi8(0x20)), _mm_set1_epi8(signed(b'a' - 10)));
                _mm_min_epu8(decimal, letter)
            }),
            PhantomData,
        )
    }

    #[inline(always)]
    fn one_on(self, next: Sse<Shuffle>) -> Sse<Shuffle> {
        Sse(vector_op!(_mm_alignr_epi8::<1>(next.0, self.0)), PhantomData)
    }

    #[inline(always)]
    fn two_on(self, next: Sse<Shuffle>) -> Sse<Shuffle> {
        Sse(vector_op!(_mm_alignr_epi8::<2>(next.0, self.0)), PhantomData)
    }

    #[inline(always)]
    fn pack(high: Sse<Shuffle>, low: Sse<Shuffle>) -> Sse<Shuffle> {
        // A 16-bit shift, with the bits it carries into the next lane cleared.
        Sse(
            vector_op!(_mm_or_si128(_mm_and_si128(_mm_slli_epi16::<4>(high.0), _mm_set1_epi8(signed(0xF0))), low.0)),
            PhantomData,
        )
    }

    #[inline(always)]
    fn select(mask: Sse<Shuffle>, yes: Sse<Shuffle>, no: Sse<Shuffle>) -> Sse<Shuffle> {
        Sse(
            vector_op!(_mm_or_si128(_mm_and_si128(mask.0, yes.0), _mm_andnot_si128(mask.0, no.0))),
            PhantomData,
        )
    }
}

impl Sse<Shuffle> {
    /// Writes the two halves of a compacted vector, of which the first keeps `len` lanes, to `out`.
    ///
    /// # Safety
    ///
    /// `len` is eight at most, and the sixteen bytes from `out` on are writable.
    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn store_halves(self, len: usize, out: *mut u8) {
        // SAFETY: an `Sse<Shuffle>` value exists only where the CPU has SSSE3, the caller has eight writable bytes from
        // `out` on, and `_mm_storel_epi64` needs no alignment.
        unsafe {
            _mm_storel_epi64(out.cast(), self.0);
        }
        // SAFETY: as above, eight bytes from a place at most eight bytes further on.
        unsafe {
            _mm_storel_epi64(out.add(len).cast(), _mm_unpackhi_epi64(self.0, self.0));
        }
    }
}

impl Compact for Sse<Shuffle> {
    #[inline(always)]
    fn compaction(self, dropped: [u8; 2]) -> Sse<Shuffle> {
        let [front, back] = compaction_of(dropped);
        self.words(front, back)
    }

    #[inline(always)]
    fn digit(self, checks: bool) -> Sse<Shuffle> {
        if !checks {
            return self.hex_value();
        }
        vector_op!({
            // One pass gives the value and says whether there is one. `0` to `9` move to the top of the range of a
            // byte, so that the saturating subtraction puts them alone at `0xF0` and up, and letters move to 0 to 5, so
            // that the saturating addition cannot bring a byte past them back below 16. The smaller of the two results
            // is the value of a digit, and 16 or more for any other byte.
            let decimal = _mm_sub_epi8(
                _mm_subs_epu8(_mm_add_epi8(self.0, _mm_set1_epi8(signed(0xFF - b'9'))), _mm_set1_epi8(6)),
                _mm_set1_epi8(signed(0xF0)),
            );
            let letter = _mm_adds_epu8(
                _mm_sub_epi8(_mm_and_si128(self.0, _mm_set1_epi8(signed(0xDF))), _mm_set1_epi8(signed(b'A'))),
                _mm_set1_epi8(10),
            );
            Sse(_mm_min_epu8(decimal, letter), PhantomData)
        })
    }

    #[inline(always)]
    fn both_digits(first: Sse<Shuffle>, second: Sse<Shuffle>) -> Sse<Shuffle> {
        // Both are below 16 where their OR is.
        let either = first.or(second);
        Sse(vector_op!(_mm_cmpeq_epi8(_mm_min_epu8(either.0, _mm_set1_epi8(0x0F)), either.0)), PhantomData)
    }

    #[inline(always)]
    fn faults(self, first: Sse<Shuffle>, second: Sse<Shuffle>, so_far: Sse<Shuffle>) -> Sse<Shuffle> {
        // A value of 16 or more moves past 128 and sets the top bit.
        let none = vector_op!(_mm_adds_epu8(first.or(second).0, _mm_set1_epi8(0x70)));
        so_far.or(self.and(Sse(none, PhantomData)))
    }

    #[inline(always)]
    fn any_fault(self) -> bool {
        self.any()
    }

    #[expect(unsafe_code, reason = "a vector load reads through a pointer")]
    #[inline(always)]
    unsafe fn load_at(self, from: *const u8) -> Sse<Shuffle> {
        // SAFETY: an `Sse<Shuffle>` value exists only where the CPU has SSSE3, the caller has sixteen readable bytes
        // from `from` on, and `_mm_loadu_si128` needs no alignment.
        Sse(unsafe { _mm_loadu_si128(from.cast()) }, PhantomData)
    }

    #[inline(always)]
    fn before(self, previous: Sse<Shuffle>) -> Sse<Shuffle> {
        Sse(vector_op!(_mm_alignr_epi8::<15>(self.0, previous.0)), PhantomData)
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn compact(self, dropped: [u8; 2], out: *mut u8) -> usize {
        let len = kept_of(dropped[0]);
        let lanes = self.pick(self.compaction(dropped));
        // SAFETY: eight lanes keep eight at most, and the caller has sixteen writable bytes from `out` on.
        unsafe {
            lanes.store_halves(len, out);
        }
        len + kept_of(dropped[1])
    }
}

/// Thirty-two bytes in an AVX register.
#[derive(Clone, Copy)]
pub(crate) struct Avx2(__m256i);

impl Avx2 {
    /// A vector of zeros, the token the kernels start from.
    #[target_feature(enable = "avx2")]
    #[inline]
    pub(crate) fn new() -> Avx2 {
        Avx2(_mm256_setzero_si256())
    }
}

impl Vector for Avx2 {
    const LANES: usize = 32;
    const FULL: u64 = 0xFFFF_FFFF;
    type Chunk = [u8; 32];

    #[inline(always)]
    fn split(bytes: &[u8]) -> (&[[u8; 32]], &[u8]) {
        bytes.as_chunks()
    }

    #[inline(always)]
    fn last(bytes: &[u8]) -> Option<&[u8; 32]> {
        bytes.last_chunk()
    }

    #[inline(always)]
    fn load(self, chunk: &[u8; 32]) -> Avx2 {
        #[expect(unsafe_code, reason = "a vector load reads through a pointer")]
        // SAFETY: an `Avx2` value exists only where the CPU has AVX2, the chunk is thirty-two readable bytes, and
        // `_mm256_loadu_si256` needs no alignment.
        let vector = unsafe { _mm256_loadu_si256(chunk.as_ptr().cast()) };
        Avx2(vector)
    }

    #[inline(always)]
    fn splat(self, byte: u8) -> Avx2 {
        Avx2(vector_op!(_mm256_set1_epi8(signed(byte))))
    }

    #[inline(always)]
    fn eq(self, other: Avx2) -> Avx2 {
        Avx2(vector_op!(_mm256_cmpeq_epi8(self.0, other.0)))
    }

    #[inline(always)]
    fn or(self, other: Avx2) -> Avx2 {
        Avx2(vector_op!(_mm256_or_si256(self.0, other.0)))
    }

    #[inline(always)]
    fn and(self, other: Avx2) -> Avx2 {
        Avx2(vector_op!(_mm256_and_si256(self.0, other.0)))
    }

    #[inline(always)]
    fn hex(self) -> Avx2 {
        Avx2(vector_op!({
            let digits = _mm256_sub_epi8(self.0, _mm256_set1_epi8(signed(b'0')));
            let digit = _mm256_cmpeq_epi8(_mm256_min_epu8(digits, _mm256_set1_epi8(9)), digits);
            let letters = _mm256_sub_epi8(_mm256_or_si256(self.0, _mm256_set1_epi8(0x20)), _mm256_set1_epi8(signed(b'a')));
            let letter = _mm256_cmpeq_epi8(_mm256_min_epu8(letters, _mm256_set1_epi8(5)), letters);
            _mm256_or_si256(digit, letter)
        }))
    }

    #[inline(always)]
    fn opaque(self) -> Avx2 {
        Avx2(vector_op!(opaque_avx2(self.0)))
    }

    #[inline(always)]
    fn mask(self) -> u64 {
        u64::from(vector_op!(_mm256_movemask_epi8(self.0)).cast_unsigned())
    }
}

impl Lookup for Avx2 {
    #[inline(always)]
    fn tables(self, ascii: AsciiBits) -> (Avx2, Avx2) {
        // `vpshufb` looks up within each 128-bit lane, so both lanes hold the tables.
        let [low, high] = ascii.words();
        #[expect(unsafe_code, reason = "a vector load reads through a pointer")]
        // SAFETY: an `Avx2` value exists only where the CPU has AVX2, the array is sixteen readable bytes, and
        // `_mm_loadu_si128` needs no alignment.
        let bit = unsafe { _mm_loadu_si128(BIT.as_ptr().cast()) };
        vector_op!((
            Avx2(_mm256_set_epi64x(high.cast_signed(), low.cast_signed(), high.cast_signed(), low.cast_signed())),
            Avx2(_mm256_broadcastsi128_si256(bit))
        ))
    }

    #[inline(always)]
    fn keep(self, bitmap: Avx2, bit: Avx2) -> Avx2 {
        Avx2(vector_op!({
            let index = _mm256_and_si256(_mm256_srli_epi16::<3>(self.0), _mm256_set1_epi8(0x0F));
            let bytes = _mm256_shuffle_epi8(bitmap.0, index);
            let bits = _mm256_shuffle_epi8(bit.0, self.0);
            let none = _mm256_cmpeq_epi8(_mm256_and_si256(bytes, bits), _mm256_setzero_si256());
            _mm256_xor_si256(none, _mm256_set1_epi8(-1))
        }))
    }

    #[inline(always)]
    fn high(self) -> Avx2 {
        Avx2(vector_op!(_mm256_cmpgt_epi8(_mm256_setzero_si256(), self.0)))
    }

    #[inline(always)]
    fn less(self, other: Avx2) -> Avx2 {
        Avx2(vector_op!(_mm256_sub_epi8(self.0, other.0)))
    }

    #[inline(always)]
    fn total(self) -> usize {
        // The sums of the two halves of each sixteen lanes, and then of both sixteens. All 32 lanes add up to 8,160 at
        // most.
        let sums = vector_op!({
            let sums = _mm256_sad_epu8(self.0, _mm256_setzero_si256());
            _mm_add_epi64(_mm256_castsi256_si128(sums), _mm256_extracti128_si256::<1>(sums))
        });
        let (low, high) = vector_op!((_mm_extract_epi16::<0>(sums), _mm_extract_epi16::<4>(sums)));
        (low + high).unsigned_abs() as usize
    }
}

impl DecodeLanes for Avx2 {
    type Narrow = Sse<Shuffle>;

    #[inline(always)]
    fn narrow(self) -> Sse<Shuffle> {
        // AVX2 implies SSSE3, so the value that proves the one proves the other.
        Sse(vector_op!(_mm256_castsi256_si128(self.0)), PhantomData)
    }

    #[inline(always)]
    fn join(self, [low, high]: [Sse<Shuffle>; 2]) -> Avx2 {
        Avx2(vector_op!(_mm256_inserti128_si256::<1>(_mm256_castsi128_si256(low.0), high.0)))
    }

    #[inline(always)]
    fn sixteen(self, k: usize) -> Sse<Shuffle> {
        if k == 0 {
            self.narrow()
        } else {
            Sse(vector_op!(_mm256_extracti128_si256::<1>(self.0)), PhantomData)
        }
    }

    #[inline(always)]
    fn hex_value(self) -> Avx2 {
        // As for sixteen lanes.
        Avx2(vector_op!({
            let decimal = _mm256_sub_epi8(self.0, _mm256_set1_epi8(signed(b'0')));
            let letter = _mm256_sub_epi8(_mm256_or_si256(self.0, _mm256_set1_epi8(0x20)), _mm256_set1_epi8(signed(b'a' - 10)));
            _mm256_min_epu8(decimal, letter)
        }))
    }

    #[inline(always)]
    fn one_on(self, next: Avx2) -> Avx2 {
        // `vpalignr` works within each 128-bit half, so the half that follows each is brought beside it first.
        Avx2(vector_op!(_mm256_alignr_epi8::<1>(_mm256_permute2x128_si256::<0x21>(self.0, next.0), self.0)))
    }

    #[inline(always)]
    fn two_on(self, next: Avx2) -> Avx2 {
        Avx2(vector_op!(_mm256_alignr_epi8::<2>(_mm256_permute2x128_si256::<0x21>(self.0, next.0), self.0)))
    }

    #[inline(always)]
    fn pack(high: Avx2, low: Avx2) -> Avx2 {
        Avx2(vector_op!(_mm256_or_si256(
            _mm256_and_si256(_mm256_slli_epi16::<4>(high.0), _mm256_set1_epi8(signed(0xF0))),
            low.0
        )))
    }

    #[inline(always)]
    fn select(mask: Avx2, yes: Avx2, no: Avx2) -> Avx2 {
        Avx2(vector_op!(_mm256_blendv_epi8(no.0, yes.0, mask.0)))
    }
}

impl Wide for Avx2 {
    type Class = (Avx2, Avx2);
    type Digits = Avx2;
    type Half = Sse<Shuffle>;
    type Faults = u32;

    #[inline(always)]
    fn class(self, ascii: AsciiBits) -> (Avx2, Avx2) {
        self.tables(ascii)
    }

    #[inline(always)]
    fn hex_digits(self, case: HexCase) -> Avx2 {
        let digits = self.narrow().load(hex_digits(case));
        Avx2(vector_op!(_mm256_broadcastsi128_si256(digits.0)))
    }

    #[inline(always)]
    fn load(self, bytes: &[u8; 32]) -> Avx2 {
        Vector::load(self, bytes)
    }

    #[inline(always)]
    fn splat(self, byte: u8) -> Avx2 {
        Vector::splat(self, byte)
    }

    #[inline(always)]
    fn eq(self, other: Avx2) -> Avx2 {
        Vector::eq(self, other)
    }

    #[inline(always)]
    fn or(self, other: Avx2) -> Avx2 {
        Vector::or(self, other)
    }

    #[inline(always)]
    fn and(self, other: Avx2) -> Avx2 {
        Vector::and(self, other)
    }

    #[inline(always)]
    fn xor(self, other: Avx2) -> Avx2 {
        Avx2(vector_op!(_mm256_xor_si256(self.0, other.0)))
    }

    #[inline(always)]
    fn kept(self, (bitmap, bit): (Avx2, Avx2), high: HighBytes) -> Avx2 {
        kept(self, bitmap, bit, high)
    }

    #[inline(always)]
    fn opaque(self) -> Avx2 {
        Vector::opaque(self)
    }

    #[inline(always)]
    fn mask(self) -> u32 {
        vector_op!(_mm256_movemask_epi8(self.0)).cast_unsigned()
    }

    #[inline(always)]
    fn all(self) -> bool {
        Wide::mask(self) == u32::MAX
    }

    #[inline(always)]
    fn any(self) -> bool {
        Wide::mask(self) != 0
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn store(self, out: *mut u8) {
        // SAFETY: an `Avx2` value exists only where the CPU has AVX2, the caller has 32 writable bytes from `out` on,
        // and `_mm256_storeu_si256` needs no alignment.
        unsafe {
            _mm256_storeu_si256(out.cast(), self.0);
        }
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn spell(self, digits: Avx2, kept: u32, out: *mut u8) -> usize {
        // As for sixteen lanes, for eight bytes at a time: the first four in the first half of a vector and the next
        // four in the second, so that one entry of the table and one shuffle spell both.
        let eights = vector_op!({
            let nibble = _mm256_set1_epi8(0x0F);
            let percent = _mm256_set1_epi8(signed(b'%'));
            // The fours of a half that come first and those that come second, each half in a half of its own.
            let order = _mm256_setr_epi32(0, 2, 4, 6, 1, 3, 5, 7);
            let bytes = _mm256_permutevar8x32_epi32(self.0, order);
            let high = _mm256_shuffle_epi8(digits.0, _mm256_and_si256(_mm256_srli_epi16::<4>(bytes), nibble));
            let low = _mm256_shuffle_epi8(digits.0, _mm256_and_si256(bytes, nibble));
            let (front, back) = (_mm256_unpacklo_epi32(bytes, high), _mm256_unpackhi_epi32(bytes, high));
            let (front_low, back_low) = (_mm256_unpacklo_epi32(low, percent), _mm256_unpackhi_epi32(low, percent));
            [
                _mm256_unpacklo_epi64(front, front_low),
                _mm256_unpackhi_epi64(front, front_low),
                _mm256_unpacklo_epi64(back, back_low),
                _mm256_unpackhi_epi64(back, back_low),
            ]
        });
        let mut len = 0;
        for (eight, mask) in eights.into_iter().zip(kept.to_le_bytes()) {
            // SAFETY: the caller has room for 32 bytes from where the output of the last eight bytes starts, which is
            // no earlier than here.
            let more = unsafe { spell_eight(Avx2(eight), mask, out.add(len)) };
            len += more;
        }
        len
    }

    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    #[inline(always)]
    unsafe fn spell_kept(self, lanes: Avx2, digits: Avx2, kept: u32, out: *mut u8) -> usize {
        // As for sixteen lanes, with the source of eight bytes in both halves of a vector, so that one shuffle gives
        // all 24 bytes that they spell at most.
        let eights = vector_op!({
            let nibble = _mm256_set1_epi8(0x0F);
            let high = _mm256_shuffle_epi8(digits.0, _mm256_and_si256(_mm256_srli_epi16::<4>(self.0), nibble));
            let low = _mm256_shuffle_epi8(digits.0, _mm256_or_si256(_mm256_and_si256(self.0, nibble), lanes.0));
            let merged = _mm256_or_si256(_mm256_and_si256(self.0, lanes.0), low);
            let (even, odd) = (_mm256_unpacklo_epi64(merged, high), _mm256_unpackhi_epi64(merged, high));
            [
                _mm256_permute4x64_epi64::<0b0100_0100>(even),
                _mm256_permute4x64_epi64::<0b0100_0100>(odd),
                _mm256_permute4x64_epi64::<0b1110_1110>(even),
                _mm256_permute4x64_epi64::<0b1110_1110>(odd),
            ]
        });
        let mut len = 0;
        for (eight, mask) in eights.into_iter().zip(kept.to_le_bytes()) {
            #[expect(clippy::indexing_slicing, reason = "a byte indexes one of the 256 entries")]
            let entry = &EIGHTS.0[usize::from(mask)];
            // First, as in [`spell_eight`].
            let more = eight_len(entry);
            let order = self.load_pair(entry);
            let spelled = Avx2(vector_op!(_mm256_or_si256(
                _mm256_shuffle_epi8(eight, order.0),
                _mm256_subs_epu8(order.0, _mm256_set1_epi8(signed(0xFF - b'%')))
            )));
            // SAFETY: the caller has room for 32 bytes from where the output of the last eight bytes starts, which is
            // no earlier than here.
            unsafe {
                Wide::store(spelled, out.add(len));
            }
            len += more;
        }
        len
    }

    const ALONE: bool = true;

    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    #[inline(always)]
    unsafe fn spell_alone(self, digits: Avx2, out: *mut u8) {
        // The digits of sixteen bytes in pairs, and three shuffles that leave a place before each pair, which the `%`
        // fills. Each half of the vectors is the output of one half of the bytes.
        let thirds = vector_op!({
            let nibble = _mm256_set1_epi8(0x0F);
            let high = _mm256_shuffle_epi8(digits.0, _mm256_and_si256(_mm256_srli_epi16::<4>(self.0), nibble));
            let low = _mm256_shuffle_epi8(digits.0, _mm256_and_si256(self.0, nibble));
            let (first, last) = (_mm256_unpacklo_epi8(high, low), _mm256_unpackhi_epi8(high, low));
            [first, _mm256_alignr_epi8::<8>(last, first), last]
        });
        for (k, (pairs, order)) in thirds.into_iter().zip(PAIR_PLACES).enumerate() {
            let order = Avx2(vector_op!(_mm256_broadcastsi128_si256(self.narrow().load(order).0)));
            let spelled = Avx2(vector_op!(_mm256_or_si256(
                _mm256_shuffle_epi8(pairs, order.0),
                _mm256_subs_epu8(order.0, _mm256_set1_epi8(signed(0xFF - b'%')))
            )));
            // SAFETY: the caller has 96 writable bytes from `out` on, of which these are the `k`th sixteen of the first
            // 48.
            unsafe {
                spelled.sixteen(0).store_at(out.add(16 * k));
            }
            // SAFETY: as above, of the last 48.
            unsafe {
                spelled.sixteen(1).store_at(out.add(48 + 16 * k));
            }
        }
    }

    #[expect(unsafe_code, reason = "a kernel that reads and writes through pointers")]
    #[inline(always)]
    unsafe fn decode_alone(self, from: *const u8, octets: usize, checks: bool, out: *mut u8) -> bool {
        let token = self.narrow();
        // Four escapes for each half of a vector. The load for the last four of the bytes starts four bytes early, so
        // that it ends with them.
        let last = 3 * octets - 16;
        // SAFETY: the caller has 24 readable bytes from `from` on at least.
        let first = unsafe { token.load_at(from) };
        // SAFETY: these are the last sixteen of the 24 or 48 bytes that the caller has.
        let end = unsafe { token.load_at(from.add(last)) };
        let (front, back) = if octets == 16 {
            // SAFETY: the caller has 48 readable bytes from `from` on.
            let second = unsafe { token.load_at(from.add(12)) };
            // SAFETY: as above.
            let third = unsafe { token.load_at(from.add(24)) };
            (DecodeLanes::join(self, [first, second]), DecodeLanes::join(self, [third, end]))
        } else {
            let both = DecodeLanes::join(self, [first, end]);
            (both, both)
        };
        let (at_once, late) = (token.load(&DIGITS_THEN_PERCENTS), token.load(&LATE_DIGITS_THEN_PERCENTS));
        let (order, early) = (DecodeLanes::join(self, [at_once, at_once]), DecodeLanes::join(self, [at_once, late]));
        let (front, back) = if octets == 16 {
            (front.pick(order), back.pick(early))
        } else {
            (front.pick(early), back.pick(early))
        };
        let digits = Avx2(vector_op!(_mm256_unpacklo_epi64(front.0, back.0))).digit(checks);
        let percents = Avx2(vector_op!(_mm256_unpackhi_epi64(front.0, back.0)));
        let mut alone = Vector::eq(percents, Vector::splat(self, b'%'));
        if checks {
            alone = Avx2(vector_op!(_mm256_andnot_si256(no_digits(digits, digits).0, alone.0)));
        }
        let decoded = vector_op!({
            // Sixteen times the first digit of each pair and the second.
            let words = _mm256_maddubs_epi16(digits.0, _mm256_set1_epi16(0x0110));
            let octets = _mm_packus_epi16(_mm256_castsi256_si128(words), _mm256_extracti128_si256::<1>(words));
            _mm_shuffle_epi32::<0b11_01_10_00>(octets)
        });
        let decoded = Sse::<Shuffle>(decoded, PhantomData);
        if octets == 16 {
            // SAFETY: the caller has sixteen writable bytes from `out` on.
            unsafe {
                decoded.store_at(out);
            }
        } else {
            // SAFETY: the caller has eight writable bytes from `out` on, and `_mm_storel_epi64` needs no alignment.
            unsafe {
                _mm_storel_epi64(out.cast(), decoded.0);
            }
        }
        Wide::mask(alone) == u32::MAX
    }

    #[inline(always)]
    fn half(self) -> Sse<Shuffle> {
        self.narrow()
    }

    #[inline(always)]
    fn join(self, halves: [Sse<Shuffle>; 2]) -> Avx2 {
        DecodeLanes::join(self, halves)
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn spell_sixteen(self, half: Sse<Shuffle>, digits: Avx2, kept: u64, out: *mut u8) -> usize {
        let (front, front_low) = first_fours(half, digits);
        let (first, second) = vector_op!((_mm256_unpacklo_epi64(front, front_low), _mm256_unpackhi_epi64(front, front_low)));
        let [mask, last, ..] = kept.to_le_bytes();
        // SAFETY: the caller has room for 32 bytes from where the output of the last eight lanes starts, which is no
        // earlier than here.
        let len = unsafe { spell_eight(Avx2(first), mask, out) };
        // SAFETY: the output of the last eight lanes starts here, and the caller has room for 32 bytes.
        let more = unsafe { spell_eight(Avx2(second), last, out.add(len)) };
        len + more
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn spell_eight(self, half: Sse<Shuffle>, digits: Avx2, kept: u8, out: *mut u8) -> usize {
        let (front, front_low) = first_fours(half, digits);
        let eight = Avx2(vector_op!(_mm256_unpacklo_epi64(front, front_low)));
        // SAFETY: the caller's promise is the same.
        unsafe { spell_eight(eight, kept, out) }
    }

    #[inline(always)]
    fn digit(self, checks: bool) -> Avx2 {
        if !checks {
            return self.hex_value();
        }
        // As for sixteen lanes.
        vector_op!({
            let decimal = _mm256_sub_epi8(
                _mm256_subs_epu8(_mm256_add_epi8(self.0, _mm256_set1_epi8(signed(0xFF - b'9'))), _mm256_set1_epi8(6)),
                _mm256_set1_epi8(signed(0xF0)),
            );
            let letter = _mm256_adds_epu8(
                _mm256_sub_epi8(_mm256_and_si256(self.0, _mm256_set1_epi8(signed(0xDF))), _mm256_set1_epi8(signed(b'A'))),
                _mm256_set1_epi8(10),
            );
            Avx2(_mm256_min_epu8(decimal, letter))
        })
    }

    #[inline(always)]
    fn escapes(self, first: Avx2, second: Avx2) -> Avx2 {
        Avx2(vector_op!(_mm256_andnot_si256(no_digits(first, second).0, self.0)))
    }

    #[inline(always)]
    fn faults(self, found: u32, first: Avx2, second: Avx2, so_far: u32) -> u32 {
        so_far | found & Wide::mask(no_digits(first, second))
    }

    #[inline(always)]
    fn no_faults(self) -> u32 {
        0
    }

    #[inline(always)]
    fn any_fault(self, faults: u32) -> bool {
        faults != 0
    }

    #[expect(unsafe_code, reason = "a vector load reads through a pointer")]
    #[inline(always)]
    unsafe fn load_at(self, from: *const u8) -> Avx2 {
        // SAFETY: an `Avx2` value exists only where the CPU has AVX2, the caller has 32 readable bytes from `from` on,
        // and `_mm256_loadu_si256` needs no alignment.
        Avx2(unsafe { _mm256_loadu_si256(from.cast()) })
    }

    #[inline(always)]
    fn before(self, previous: Avx2) -> Avx2 {
        // `vpalignr` works within each 128-bit half, so the half that precedes each is brought beside it first.
        Avx2(vector_op!(_mm256_alignr_epi8::<15>(
            self.0,
            _mm256_permute2x128_si256::<0x21>(previous.0, self.0)
        )))
    }

    #[inline(always)]
    fn at_end(self) -> Avx2 {
        DecodeLanes::two_on(self, Vector::splat(self, 0))
    }

    #[inline(always)]
    fn octet(high: Avx2, low: Avx2) -> Avx2 {
        DecodeLanes::pack(high, low)
    }

    #[inline(always)]
    fn select(lanes: Avx2, yes: Avx2, no: Avx2) -> Avx2 {
        Avx2(vector_op!(blend_avx2(lanes.0, yes.0, no.0)))
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn compact(self, dropped: u32, out: *mut u8) -> usize {
        // One shuffle for all four halves, each within its own 128-bit half.
        let [first, second, third, fourth] = dropped.to_le_bytes();
        let token = self.narrow();
        let order = DecodeLanes::join(self, [token.compaction([first, second]), token.compaction([third, fourth])]);
        let lanes = Avx2(vector_op!(_mm256_shuffle_epi8(self.0, order.0)));
        let (low, high) = (lanes.sixteen(0).0, lanes.sixteen(1).0);
        let (len, more) = (kept_of(first), kept_of(third));
        // SAFETY: an `Avx2` value exists only where the CPU has AVX2, eight lanes keep eight at most, and the caller
        // has 32 writable bytes from `out` on.
        unsafe {
            store_halves_avx2(low, len, out);
        }
        let len = len + kept_of(second);
        // SAFETY: as above, and the first sixteen lanes gave sixteen at most, so sixteen bytes more are writable from
        // the end of their output on.
        unsafe {
            store_halves_avx2(high, more, out.add(len));
        }
        len + more + kept_of(fourth)
    }
}

/// The lanes of `yes` where the top bit of `lanes` is set, and of `no` elsewhere.
///
/// LLVM turns the intrinsic into a compare whose result is one bit for each lane, and spreads the bits again by a shift
/// where the lanes come from another basic block, two instructions more for each of the two it needs.
#[target_feature(enable = "avx2")]
#[inline]
fn blend_avx2(lanes: __m256i, yes: __m256i, no: __m256i) -> __m256i {
    // Miri runs no `asm!`.
    if cfg!(miri) {
        return _mm256_blendv_epi8(no, yes, lanes);
    }
    let blend: __m256i;
    #[expect(unsafe_code, reason = "an instruction that the compiler does not keep")]
    // SAFETY: it reads and writes registers alone, and the CPU has AVX2.
    unsafe {
        asm!(
            "vpblendvb {blend}, {no}, {yes}, {lanes}",
            blend = lateout(ymm_reg) blend,
            no = in(ymm_reg) no,
            yes = in(ymm_reg) yes,
            lanes = in(ymm_reg) lanes,
            options(pure, nomem, nostack, preserves_flags)
        );
    }
    blend
}

/// Writes the first eight lanes of `lanes` to `out`, and the last eight `len` bytes further on.
///
/// LLVM shuffles the last eight to the front and stores those, one instruction more on the port that every shuffle
/// takes, where `vmovhps` stores them from where they are. Miri runs no `asm!`, and where a pointer has 32 of the 64
/// bits of a register, the others are undefined in an operand, so the intrinsics stand there.
///
/// A sanitizer does not see these stores. The tests with pages that cannot be written find one that is out of bounds.
///
/// # Safety
///
/// `len` is eight at most, and the sixteen bytes from `out` on are writable.
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn store_halves_avx2(lanes: __m128i, len: usize, out: *mut u8) {
    #[cfg(any(miri, all(target_arch = "x86_64", target_pointer_width = "32")))]
    {
        // SAFETY: the caller has eight writable bytes from `out` on, and the instruction needs no alignment.
        unsafe {
            _mm_storel_epi64(out.cast(), lanes);
        }
        // SAFETY: as above, from `len` bytes further on.
        unsafe {
            _mm_storel_epi64(out.add(len).cast(), _mm_unpackhi_epi64(lanes, lanes));
        }
    }
    #[cfg(not(any(miri, all(target_arch = "x86_64", target_pointer_width = "32"))))]
    // SAFETY: the CPU has AVX2, the caller has eight writable bytes from `out` on and from `len` bytes further on, and
    // neither instruction needs an alignment.
    unsafe {
        asm!(
            "vmovlps qword ptr [{out}], {lanes}",
            "vmovhps qword ptr [{out} + {len}], {lanes}",
            out = in(reg) out,
            len = in(reg) len,
            lanes = in(xmm_reg) lanes,
            options(nostack, preserves_flags)
        );
    }
}

/// `lanes` as [`Vector::opaque`] gives them. A function of its own, since `asm!` takes the registers of AVX only where
/// the feature is enabled, as it is not for a trait method.
#[target_feature(enable = "avx2")]
#[inline]
fn opaque_avx2(lanes: __m256i) -> __m256i {
    // Miri runs no `asm!`.
    if cfg!(miri) {
        return lanes;
    }
    let opaque: __m256i;
    #[expect(unsafe_code, reason = "an empty `asm!` whose result the compiler knows nothing of")]
    // SAFETY: it has no instruction, and gives the register back as it got it.
    unsafe {
        asm!("/* {0} */", inlateout(ymm_reg) lanes => opaque, options(pure, nomem, nostack, preserves_flags));
    }
    opaque
}

/// The shuffles that leave a place for `%` before each pair of digits: the first third of the output of sixteen bytes
/// from the pairs of the first eight, the second from those of the middle eight, and the last from those of the last
/// eight. `0xFF` picks zero.
const PAIR_PLACES: [&[u8; 16]; 3] = [
    &[0xFF, 0, 1, 0xFF, 2, 3, 0xFF, 4, 5, 0xFF, 6, 7, 0xFF, 8, 9, 0xFF],
    &[2, 3, 0xFF, 4, 5, 0xFF, 6, 7, 0xFF, 8, 9, 0xFF, 10, 11, 0xFF, 12],
    &[5, 0xFF, 6, 7, 0xFF, 8, 9, 0xFF, 10, 11, 0xFF, 12, 13, 0xFF, 14, 15],
];

/// The digits of four escapes in a row, and then each of their `%` twice.
const DIGITS_THEN_PERCENTS: [u8; 16] = [1, 2, 4, 5, 7, 8, 10, 11, 0, 3, 6, 9, 0, 3, 6, 9];

/// The same for escapes that start four bytes further on.
const LATE_DIGITS_THEN_PERCENTS: [u8; 16] = [5, 6, 8, 9, 11, 12, 14, 15, 4, 7, 10, 13, 4, 7, 10, 13];

impl Avx2 {
    /// The lanes that `index` names, within each half, as [`Expand::pick`] gives them.
    #[inline(always)]
    fn pick(self, index: Avx2) -> Avx2 {
        Avx2(vector_op!(_mm256_shuffle_epi8(self.0, index.0)))
    }
}

/// The lanes where one of two values that [`digit`](Wide::digit) gave with `checks` is that of no digit, which only
/// their top bit says: a value of 16 or more moves past 128. That bit is all that a mask and a blend read.
#[inline(always)]
fn no_digits(first: Avx2, second: Avx2) -> Avx2 {
    // LLVM writes the addition and the mask that reads it as a maximum, a compare and two shifts where it sees both.
    let none = Avx2(vector_op!(_mm256_adds_epu8(_mm256_or_si256(first.0, second.0), _mm256_set1_epi8(0x70))));
    Vector::opaque(none)
}

/// The fours of the sixteen bytes of `half`, the first and the third in the first half of a vector and the others in
/// the second, each four beside its high digits, and beside them their low digits and `%`.
#[inline(always)]
fn first_fours(half: Sse<Shuffle>, digits: Avx2) -> (__m256i, __m256i) {
    vector_op!({
        let nibble = _mm256_set1_epi8(0x0F);
        let order = _mm256_setr_epi32(0, 2, 0, 2, 1, 3, 1, 3);
        let bytes = _mm256_permutevar8x32_epi32(_mm256_castsi128_si256(half.0), order);
        let high = _mm256_shuffle_epi8(digits.0, _mm256_and_si256(_mm256_srli_epi16::<4>(bytes), nibble));
        let low = _mm256_shuffle_epi8(digits.0, _mm256_and_si256(bytes, nibble));
        (_mm256_unpacklo_epi32(bytes, high), _mm256_unpacklo_epi32(low, _mm256_set1_epi8(signed(b'%'))))
    })
}

/// Writes the output of eight bytes to `out` and returns its length. `eight` holds in each half four bytes, their high
/// digits, their low digits and `%`, and `kept` marks the bytes that stay.
///
/// # Safety
///
/// The 32 bytes from `out` on are writable.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
unsafe fn spell_eight(eight: Avx2, kept: u8, out: *mut u8) -> usize {
    #[expect(clippy::indexing_slicing, reason = "a byte indexes one of the 256 entries")]
    let order = &PAIRS_OF_FOURS.0[usize::from(kept)];
    let [first, both] = order;
    // The lengths are read before the vector that holds them too. Behind it the compiler takes them from the vector, and
    // that move is slower than a load and holds up where the next output goes.
    let (first_len, len) = (four_len(first), four_len(both));
    let spelled = Avx2(vector_op!(_mm256_shuffle_epi8(eight.0, eight.load_pair(order).0)));
    // SAFETY: the caller has 32 writable bytes from `out` on.
    unsafe {
        spelled.sixteen(0).store_at(out);
    }
    // SAFETY: the output of the first four bytes has at most twelve, and the caller has 32 writable bytes from `out`
    // on.
    unsafe {
        spelled.sixteen(1).store_at(out.add(first_len));
    }
    len
}

impl Avx2 {
    /// The vector of two sixteens that lie one after the other in memory.
    #[inline(always)]
    fn load_pair(self, pair: &[[u8; 16]; 2]) -> Avx2 {
        match pair.as_flattened().first_chunk::<32>() {
            Some(bytes) => Vector::load(self, bytes),
            None => self,
        }
    }
}
