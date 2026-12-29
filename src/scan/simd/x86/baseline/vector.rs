//! What the kernels of the SSE2 level take from their vector beside the common operations: the compares that stand in for
//! a class lookup, and the stores of short input.
#![expect(clippy::inline_always, reason = "vector methods must inline into the functions compiled with SSE2")]

use crate::{
    HexCase,
    scan::simd::{
        vector::{Vector, Words},
        x86::{
            baseline::class::Marks,
            sse::{Baseline, Sse, signed},
        },
    },
};
// The two architectures name the same intrinsics, so one list serves both.
use arch::{
    _mm_add_epi8,
    _mm_and_si128,
    _mm_cmpeq_epi8,
    _mm_cmpgt_epi8,
    _mm_cvtsi128_si32,
    _mm_or_si128,
    _mm_set1_epi8,
    _mm_set1_epi64x,
    _mm_setzero_si128,
    _mm_srli_epi16,
    _mm_srli_epi64,
    _mm_storel_epi64,
    _mm_storeu_si128,
    _mm_unpackhi_epi8,
    _mm_unpackhi_epi16,
    _mm_unpackhi_epi64,
    _mm_unpacklo_epi8,
    _mm_unpacklo_epi16,
    _mm_xor_si128,
};
#[cfg(target_arch = "x86")]
use core::arch::x86 as arch;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64 as arch;
use core::marker::PhantomData;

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
