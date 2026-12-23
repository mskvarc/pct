//! The x86 vector types: sixteen bytes with SSE2, which every x86-64 CPU has, the same with the SSSE3 shuffle, and
//! thirty-two bytes with AVX2.
#![expect(
    clippy::inline_always,
    reason = "vector methods must inline into the functions compiled with SSE2, SSSE3 or AVX2"
)]

use crate::scan::{
    AsciiBits,
    simd::vector::{BIT, DecodeLanes, Expand, Lookup, Vector, Words},
};
// The two architectures name the same intrinsics, so one list serves both.
use arch::{
    __m128i,
    __m256i,
    _mm_adds_epu8,
    _mm_alignr_epi8,
    _mm_and_si128,
    _mm_andnot_si128,
    _mm_cmpeq_epi8,
    _mm_cmplt_epi8,
    _mm_loadu_si128,
    _mm_min_epu8,
    _mm_movemask_epi8,
    _mm_or_si128,
    _mm_set_epi64x,
    _mm_set1_epi8,
    _mm_setzero_si128,
    _mm_shuffle_epi8,
    _mm_slli_epi16,
    _mm_srli_epi16,
    _mm_storel_epi64,
    _mm_storeu_si128,
    _mm_sub_epi8,
    _mm_unpackhi_epi64,
    _mm_unpacklo_epi64,
    _mm_xor_si128,
    _mm256_alignr_epi8,
    _mm256_and_si256,
    _mm256_blendv_epi8,
    _mm256_broadcastsi128_si256,
    _mm256_castsi128_si256,
    _mm256_castsi256_si128,
    _mm256_cmpeq_epi8,
    _mm256_cmpgt_epi8,
    _mm256_extracti128_si256,
    _mm256_inserti128_si256,
    _mm256_loadu_si256,
    _mm256_min_epu8,
    _mm256_movemask_epi8,
    _mm256_or_si256,
    _mm256_permute2x128_si256,
    _mm256_set_epi64x,
    _mm256_set1_epi8,
    _mm256_setzero_si256,
    _mm256_shuffle_epi8,
    _mm256_slli_epi16,
    _mm256_srli_epi16,
    _mm256_sub_epi8,
    _mm256_xor_si256,
};
#[cfg(target_arch = "x86")]
use core::arch::x86 as arch;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64 as arch;
use core::marker::PhantomData;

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
}

impl<L: Copy> Words for Sse<L> {
    #[inline(always)]
    fn words(self, low: u64, high: u64) -> Sse<L> {
        Sse(vector_op!(_mm_set_epi64x(high.cast_signed(), low.cast_signed())), PhantomData)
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
    fn shuffle(low: Sse<Shuffle>, high: Sse<Shuffle>, index: Sse<Shuffle>) -> Sse<Shuffle> {
        // `pshufb` gives zero where bit 7 of the index is set and reads only its low nibble. Adding `0x70` with
        // saturation sets bit 7 of the indices 16 to 31 alone, and subtracting 16 sets it for 0 to 15 alone, so each
        // shuffle fills the lanes of its own vector and the OR joins them.
        Sse(
            vector_op!(_mm_or_si128(
                _mm_shuffle_epi8(low.0, _mm_adds_epu8(index.0, _mm_set1_epi8(0x70))),
                _mm_shuffle_epi8(high.0, _mm_sub_epi8(index.0, _mm_set1_epi8(16)))
            )),
            PhantomData,
        )
    }

    #[inline(always)]
    fn upper(self) -> Sse<Shuffle> {
        Sse(vector_op!(_mm_unpackhi_epi64(self.0, self.0)), PhantomData)
    }

    #[inline(always)]
    fn store_low(self, out: &mut [u8; 8]) {
        #[expect(unsafe_code, reason = "a vector store writes through a pointer")]
        // SAFETY: an `Sse<Shuffle>` value exists only where the CPU has SSSE3, the array is the eight writable bytes
        // that `_mm_storel_epi64` writes, and it needs no alignment.
        unsafe {
            _mm_storel_epi64(out.as_mut_ptr().cast(), self.0);
        }
    }

    #[inline(always)]
    fn store(self, out: &mut [u8; 16]) {
        #[expect(unsafe_code, reason = "a vector store writes through a pointer")]
        // SAFETY: an `Sse<Shuffle>` value exists only where the CPU has SSSE3, the array is sixteen writable bytes, and
        // `_mm_storeu_si128` needs no alignment.
        unsafe {
            _mm_storeu_si128(out.as_mut_ptr().cast(), self.0);
        }
    }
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
