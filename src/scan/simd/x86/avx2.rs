//! The x86 vector of thirty-two bytes, with AVX2. Its halves are the vector of `sse` with the SSSE3 shuffle, which AVX2
//! implies.
#![expect(clippy::inline_always, reason = "vector methods must inline into the functions compiled with AVX2")]

use crate::{
    HexCase,
    scan::{
        AsciiBits,
        HighBytes,
        simd::{
            encoder::hex_digits,
            stops::kept,
            tables::{EIGHTS, PAIRS_OF_FOURS, eight_len, four_len, kept_of},
            vector::{BIT, Compact, DecodeLanes, Expand, Lookup, Vector},
            wide::Wide,
            x86::sse::{Shuffle, Sse, signed},
        },
    },
};
// The two architectures name the same intrinsics, so one list serves both.
use arch::{
    __m128i,
    __m256i,
    _mm_add_epi64,
    _mm_extract_epi16,
    _mm_loadu_si128,
    _mm_packus_epi16,
    _mm_shuffle_epi32,
    _mm_storel_epi64,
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
            _mm_storel_epi64(out.add(len).cast(), arch::_mm_unpackhi_epi64(lanes, lanes));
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
