//! The x86 vector of sixteen bytes: with SSE2, which every x86-64 CPU has, and the same with the SSSE3 shuffle. What the
//! kernels of the SSE2 level take beside the common operations is in `baseline`.
#![expect(clippy::inline_always, reason = "vector methods must inline into the functions compiled with SSE2 or SSSE3")]

use crate::scan::{
    AsciiBits,
    simd::{
        tables::{EIGHTS, FOURS, compaction_of, eight_len, four_len, kept_of},
        vector::{BIT, Compact, DecodeLanes, Expand, Lookup, Vector, Words},
    },
};
// The two architectures name the same intrinsics, so one list serves both.
use arch::{
    __m128i,
    _mm_add_epi8,
    _mm_adds_epu8,
    _mm_alignr_epi8,
    _mm_and_si128,
    _mm_andnot_si128,
    _mm_cmpeq_epi8,
    _mm_cmplt_epi8,
    _mm_extract_epi16,
    _mm_loadu_si128,
    _mm_min_epu8,
    _mm_movemask_epi8,
    _mm_or_si128,
    _mm_sad_epu8,
    _mm_set_epi32,
    _mm_set_epi64x,
    _mm_set1_epi8,
    _mm_setzero_si128,
    _mm_shuffle_epi8,
    _mm_slli_epi16,
    _mm_srli_epi16,
    _mm_storel_epi64,
    _mm_storeu_si128,
    _mm_sub_epi8,
    _mm_subs_epu8,
    _mm_unpackhi_epi32,
    _mm_unpackhi_epi64,
    _mm_unpacklo_epi32,
    _mm_unpacklo_epi64,
    _mm_xor_si128,
};
#[cfg(target_arch = "x86")]
use core::arch::x86 as arch;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64 as arch;
use core::{arch::asm, marker::PhantomData};

/// `byte` as the `i8` the intrinsics take.
pub(super) const fn signed(byte: u8) -> i8 {
    byte.cast_signed()
}

/// SSE2 without the shuffle.
#[derive(Clone, Copy)]
pub(crate) enum Baseline {}

/// SSE2 with the SSSE3 shuffle.
#[derive(Clone, Copy)]
pub(crate) enum Shuffle {}

/// Sixteen bytes in an SSE register, with the instructions `L` names.
///
/// A value is the proof that the CPU runs those. The fields are open to the x86 backend alone, which fills them in
/// methods of a value that has such a proof.
#[derive(Clone, Copy)]
pub(crate) struct Sse<L>(pub(super) __m128i, pub(super) PhantomData<L>);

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
    // First, as in the `spell_eight` of the module `avx2`.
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
        // First, as in the `spell_eight` of the module `avx2`.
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
