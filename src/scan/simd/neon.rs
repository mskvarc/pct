//! The AArch64 NEON backend. NEON is part of the AArch64 baseline, so it is chosen at compile time with no detection.
//!
//! This module compiles only where the target enables NEON, as the `cfg_if!` of `scan` requires, so its entry points run
//! the kernels themselves, with no function compiled for the feature in between.
#![expect(clippy::inline_always, reason = "vector methods must inline into the functions compiled with NEON")]

#[cfg(feature = "alloc")]
pub(crate) use crate::scan::simd::split::{Splitter, take_sequence};
use crate::scan::{
    AsciiBits,
    Escapes,
    HighBytes,
    ScanClass,
    Spelling,
    mode::Mode,
    simd::{
        decoder::{self, Stored},
        encoder,
        stops,
        validator,
        vector::{BIT, DecodeLanes, Expand, Lookup, Vector, Words},
    },
};
#[cfg(feature = "alloc")]
use crate::scan::{DecodeWhole, simd::split};
#[cfg(any(test, pct_fuzzing))]
use crate::scan::{
    backends::{CountStops, Decode, Encode, EncodeShort, FindStop, Validate, Variants, short_check, spelled_small},
    room_for,
};
#[cfg(feature = "alloc")]
use alloc::string::String;
#[cfg(any(test, pct_fuzzing))]
use alloc::vec::Vec;
use core::arch::aarch64::{
    uint8x16_t,
    uint8x16x2_t,
    vandq_u8,
    vbslq_u8,
    vceqq_u8,
    vcltq_u8,
    vcltzq_s8,
    vcombine_u8,
    vcreate_u8,
    vdupq_n_u8,
    veorq_u8,
    vextq_u8,
    vget_low_u8,
    vgetq_lane_u16,
    vgetq_lane_u32,
    vgetq_lane_u64,
    vld1q_u8,
    vmaxvq_u8,
    vminq_u8,
    vminvq_u8,
    vorrq_u8,
    vpaddq_u8,
    vqtbl1q_u8,
    vqtbl2q_u8,
    vreinterpretq_s8_u8,
    vreinterpretq_u8_u64,
    vreinterpretq_u16_u8,
    vreinterpretq_u32_u8,
    vreinterpretq_u64_u8,
    vshrq_n_u8,
    vsliq_n_u8,
    vst1_u8,
    vst1q_u8,
    vsubq_u8,
    vtstq_u8,
    vzip1q_u64,
    vzip2q_u64,
};

/// Sixteen bytes in a NEON register.
#[derive(Clone, Copy)]
pub(crate) struct Neon(uint8x16_t);

impl Neon {
    /// A vector of zeros, the token the kernels start from. The target enables NEON.
    #[inline(always)]
    fn new() -> Neon {
        Neon(feature_call!(vdupq_n_u8(0)))
    }
}

impl Vector for Neon {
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
    fn load(self, chunk: &[u8; 16]) -> Neon {
        #[expect(unsafe_code, reason = "a vector load reads through a pointer")]
        // SAFETY: a `Neon` value exists only where the CPU has NEON, the chunk is sixteen readable bytes, and `vld1q_u8`
        // needs no alignment.
        let vector = unsafe { vld1q_u8(chunk.as_ptr()) };
        Neon(vector)
    }

    #[inline(always)]
    fn splat(self, byte: u8) -> Neon {
        Neon(vector_op!(vdupq_n_u8(byte)))
    }

    #[inline(always)]
    fn eq(self, other: Neon) -> Neon {
        Neon(vector_op!(vceqq_u8(self.0, other.0)))
    }

    #[inline(always)]
    fn or(self, other: Neon) -> Neon {
        Neon(vector_op!(vorrq_u8(self.0, other.0)))
    }

    #[inline(always)]
    fn and(self, other: Neon) -> Neon {
        Neon(vector_op!(vandq_u8(self.0, other.0)))
    }

    #[inline(always)]
    fn hex(self) -> Neon {
        Neon(vector_op!({
            let digit = vcltq_u8(vsubq_u8(self.0, vdupq_n_u8(b'0')), vdupq_n_u8(10));
            let letter = vcltq_u8(vsubq_u8(vorrq_u8(self.0, vdupq_n_u8(0x20)), vdupq_n_u8(b'a')), vdupq_n_u8(6));
            vorrq_u8(digit, letter)
        }))
    }

    #[inline(always)]
    fn mask(self) -> u64 {
        // One distinct bit per lane, then three pairwise additions: the first two bytes hold lanes 0-7 and 8-15.
        u64::from(vector_op!({
            let bits = vcreate_u8(0x8040_2010_0804_0201);
            let lanes = vandq_u8(self.0, vcombine_u8(bits, bits));
            let pairs = vpaddq_u8(lanes, lanes);
            let quads = vpaddq_u8(pairs, pairs);
            vgetq_lane_u16::<0>(vreinterpretq_u16_u8(vpaddq_u8(quads, quads)))
        }))
    }

    #[inline(always)]
    fn all(self) -> bool {
        vector_op!(vminvq_u8(self.0)) == 0xFF
    }

    #[inline(always)]
    fn any(self) -> bool {
        vector_op!(vmaxvq_u8(self.0)) != 0
    }

    #[inline(always)]
    fn masks<const N: usize>(lanes: [Neon; N]) -> u64 {
        // One distinct bit per lane, then pairwise additions across the vectors: the third round leaves one byte for
        // every eight lanes, so up to 64 lanes take one mask to a general register, where a mask each would take four.
        vector_op!({
            let bits = vcreate_u8(0x8040_2010_0804_0201);
            let bits = vcombine_u8(bits, bits);
            let mut weighed = lanes;
            for lanes in &mut weighed {
                *lanes = Neon(vandq_u8(lanes.0, bits));
            }
            match *weighed.as_slice() {
                [Neon(a), Neon(b)] => {
                    let pairs = vpaddq_u8(a, b);
                    let quads = vpaddq_u8(pairs, pairs);
                    u64::from(vgetq_lane_u32::<0>(vreinterpretq_u32_u8(vpaddq_u8(quads, quads))))
                }
                [Neon(a), Neon(b), Neon(c)] => {
                    let quads = vpaddq_u8(vpaddq_u8(a, b), vpaddq_u8(c, c));
                    vgetq_lane_u64::<0>(vreinterpretq_u64_u8(vpaddq_u8(quads, quads))) & 0xFFFF_FFFF_FFFF
                }
                [Neon(a), Neon(b), Neon(c), Neon(d)] => {
                    let quads = vpaddq_u8(vpaddq_u8(a, b), vpaddq_u8(c, d));
                    vgetq_lane_u64::<0>(vreinterpretq_u64_u8(vpaddq_u8(quads, quads)))
                }
                _ => lanes.iter().enumerate().fold(0, |mask, (n, lanes)| mask | lanes.mask() << (16 * n)),
            }
        })
    }
}

impl Lookup for Neon {
    #[inline(always)]
    fn tables(self, ascii: AsciiBits) -> (Neon, Neon) {
        let [low, high] = ascii.words();
        (self.words(low, high), self.load(&BIT))
    }

    #[inline(always)]
    fn keep(self, bitmap: Neon, bit: Neon) -> Neon {
        Neon(vector_op!({
            let bytes = vqtbl1q_u8(bitmap.0, vshrq_n_u8::<3>(self.0));
            let bits = vqtbl1q_u8(bit.0, vandq_u8(self.0, vdupq_n_u8(0x07)));
            vtstq_u8(bytes, bits)
        }))
    }

    #[inline(always)]
    fn high(self) -> Neon {
        Neon(vector_op!(vcltzq_s8(vreinterpretq_s8_u8(self.0))))
    }
}

impl Words for Neon {
    #[inline(always)]
    fn words(self, low: u64, high: u64) -> Neon {
        Neon(vector_op!(vcombine_u8(vcreate_u8(low), vcreate_u8(high))))
    }
}

impl Expand for Neon {
    #[inline(always)]
    fn xor(self, other: Neon) -> Neon {
        Neon(vector_op!(veorq_u8(self.0, other.0)))
    }

    #[inline(always)]
    fn digits(self, table: Neon) -> (Neon, Neon) {
        vector_op!((
            Neon(vqtbl1q_u8(table.0, vshrq_n_u8::<4>(self.0))),
            Neon(vqtbl1q_u8(table.0, vandq_u8(self.0, vdupq_n_u8(0x0F))))
        ))
    }

    #[inline(always)]
    fn halves(self, other: Neon) -> (Neon, Neon) {
        vector_op!({
            let (a, b) = (vreinterpretq_u64_u8(self.0), vreinterpretq_u64_u8(other.0));
            (Neon(vreinterpretq_u8_u64(vzip1q_u64(a, b))), Neon(vreinterpretq_u8_u64(vzip2q_u64(a, b))))
        })
    }

    #[inline(always)]
    fn pick(self, index: Neon) -> Neon {
        Neon(vector_op!(vqtbl1q_u8(self.0, index.0)))
    }

    #[inline(always)]
    fn shuffle(low: Neon, high: Neon, index: Neon) -> Neon {
        Neon(vector_op!(vqtbl2q_u8(uint8x16x2_t(low.0, high.0), index.0)))
    }

    #[inline(always)]
    fn upper(self) -> Neon {
        Neon(vector_op!(vextq_u8::<8>(self.0, self.0)))
    }

    #[inline(always)]
    fn store_low(self, out: &mut [u8; 8]) {
        #[expect(unsafe_code, reason = "a vector store writes through a pointer")]
        // SAFETY: a `Neon` value exists only where the CPU has NEON, the array is the eight writable bytes that
        // `vst1_u8` writes, and it needs no alignment.
        unsafe {
            vst1_u8(out.as_mut_ptr(), vget_low_u8(self.0));
        }
    }

    #[inline(always)]
    fn store(self, out: &mut [u8; 16]) {
        #[expect(unsafe_code, reason = "a vector store writes through a pointer")]
        // SAFETY: a `Neon` value exists only where the CPU has NEON, the array is sixteen writable bytes, and `vst1q_u8`
        // needs no alignment.
        unsafe {
            vst1q_u8(out.as_mut_ptr(), self.0);
        }
    }
}

impl DecodeLanes for Neon {
    type Narrow = Neon;

    #[inline(always)]
    fn narrow(self) -> Neon {
        self
    }

    #[inline(always)]
    fn join(self, [narrow, _]: [Neon; 2]) -> Neon {
        narrow
    }

    #[inline(always)]
    fn sixteen(self, _k: usize) -> Neon {
        self
    }

    #[inline(always)]
    fn hex_value(self) -> Neon {
        // Whichever of the two ranges a digit is not in puts it far above the value the other gives.
        Neon(vector_op!(vminq_u8(
            vsubq_u8(self.0, vdupq_n_u8(b'0')),
            vsubq_u8(vorrq_u8(self.0, vdupq_n_u8(0x20)), vdupq_n_u8(b'a' - 10))
        )))
    }

    #[inline(always)]
    fn one_on(self, next: Neon) -> Neon {
        Neon(vector_op!(vextq_u8::<1>(self.0, next.0)))
    }

    #[inline(always)]
    fn two_on(self, next: Neon) -> Neon {
        Neon(vector_op!(vextq_u8::<2>(self.0, next.0)))
    }

    #[inline(always)]
    fn pack(high: Neon, low: Neon) -> Neon {
        Neon(vector_op!(vsliq_n_u8::<4>(low.0, high.0)))
    }

    #[inline(always)]
    fn select(mask: Neon, yes: Neon, no: Neon) -> Neon {
        Neon(vector_op!(vbslq_u8(mask.0, yes.0, no.0)))
    }
}

/// The position of the first byte of `hay` that `class` does not pass, or the length of `hay`.
pub(crate) fn find_stop(hay: &[u8], class: &ScanClass) -> usize {
    stops::find_stop(Neon::new(), hay, class)
}

/// The position of the first byte of `hay`, shorter than 32 bytes, that `class` does not pass, or the length of `hay`.
#[inline]
pub(crate) fn find_stop_short(hay: &[u8], class: &ScanClass) -> usize {
    stops::find_stop_short(Neon::new(), hay, class.ascii(), class.high())
}

/// The number of bytes of `hay` that `class` does not pass.
pub(crate) fn count_stops(hay: &[u8], class: &ScanClass) -> usize {
    stops::count_stops(Neon::new(), hay, class)
}

/// The number of bytes of `hay`, shorter than 32 bytes, that `class` does not pass.
#[inline]
pub(crate) fn count_stops_short(hay: &[u8], class: &ScanClass) -> usize {
    stops::count_stops_short(Neon::new(), hay, class.ascii(), class.high())
}

/// The bytes of `src`, shorter than 64 bytes, that the class of the ASCII bytes `ascii` and the treatment `high` of
/// non-ASCII bytes does not pass, as one bit each.
#[inline(always)]
pub(crate) fn stops_small(src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    if src.len() < 32 {
        stops_short(src, ascii, high)
    } else {
        stops_medium(src, ascii, high)
    }
}

/// [`stops_small`] of fewer than 32 bytes.
#[inline]
fn stops_short(src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    stops::stops_short(Neon::new(), src, ascii, high)
}

/// [`stops_small`] of 32 to 63 bytes, out of line, so that the short path stays small.
#[inline(never)]
fn stops_medium(src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    stops::stops_medium(Neon::new(), src, ascii, high)
}

/// Escapes `src` into `out` as `escapes` says, sixteen bytes at a time and the end of the input too, and returns how
/// many bytes it read and wrote.
pub(crate) fn encode(src: &[u8], escapes: &Escapes, out: &mut [u8]) -> (usize, usize) {
    encoder::encode(Neon::new(), src, escapes, out)
}

/// Escapes the bytes of `src`, which fills `N` sixteens, that `stops` marks, as `spelling` says, into `out`, and
/// returns the length of the output.
pub(crate) fn escape_small<const N: usize, const ROOM: usize>(src: &[u8], stops: u64, _ascii: AsciiBits, spelling: Spelling, out: &mut [u8; ROOM]) -> usize {
    encoder::escape_small::<_, N, ROOM>(Neon::new(), src, stops, spelling, out)
}

/// Escapes the bytes of `src`, shorter than 64 bytes, that `stops` marks, as `spelling` says, into a new string.
#[cfg(feature = "alloc")]
#[inline(always)]
pub(crate) fn escape_to_string(src: &[u8], stops: u64, _ascii: AsciiBits, spelling: Spelling) -> String {
    if src.len() <= 16 {
        escape_one(src, stops, spelling)
    } else {
        escape_more(src, stops, spelling)
    }
}

/// [`escape_to_string`] of at most sixteen bytes, out of line, so that it saves its own registers alone.
#[cfg(feature = "alloc")]
#[inline(never)]
fn escape_one(src: &[u8], stops: u64, spelling: Spelling) -> String {
    encoder::escape_one(Neon::new(), src, stops, spelling)
}

/// [`escape_to_string`] of 17 to 63 bytes, out of line for the same reason.
#[cfg(feature = "alloc")]
#[inline(never)]
fn escape_more(src: &[u8], stops: u64, spelling: Spelling) -> String {
    encoder::escape_more(Neon::new(), src, stops, spelling)
}

/// Whether the escapes of `bytes`, at most 32 of them, are known to be valid without the full check.
#[inline]
pub(crate) fn surely_valid(bytes: &[u8]) -> bool {
    validator::surely_valid(Neon::new(), bytes)
}

/// Checks that every `%` of `bytes`, at most 32 of them, starts an escape.
///
/// Out of line: inlined at both call sites of the validation, it doubled that function, and 8 bytes took 1.05 to 1.11
/// times as long on an Apple M3 Max (the measurement of 2026-12-20).
#[inline(never)]
pub(crate) fn validate_short(bytes: &[u8]) -> Result<(), usize> {
    validator::validate_short(Neon::new(), bytes)
}

/// Checks that every `%` of `bytes`, 33 to 63 of them, starts an escape.
pub(crate) fn validate_medium(bytes: &[u8]) -> Result<(), usize> {
    validator::validate_medium(Neon::new(), bytes)
}

/// Checks that every `%` of `bytes` starts an escape.
pub(crate) fn validate(bytes: &[u8]) -> Result<(), usize> {
    validator::validate(Neon::new(), bytes)
}

/// Whether `bytes`, at most 32 of them, hold nothing that decoding in mode `M` stops at.
#[inline]
pub(crate) fn nothing_to_decode<M: Mode>(bytes: &[u8]) -> bool {
    decoder::nothing_to_decode::<_, M>(Neon::new(), bytes)
}

/// The marks of the first 64 bytes of the form `rest`, for its splitter. Out of line: one call serves every pair of
/// the window, and the kernel stays out of each loop over the pairs of a form.
#[cfg(feature = "alloc")]
#[inline(never)]
pub(crate) fn split_window(rest: &[u8]) -> Splitter {
    split::window(Neon::new(), rest)
}

/// Decodes `src`, shorter than 64 bytes, in mode `M`: by its function out of line, from which the kernel is a jump away.
#[cfg(feature = "alloc")]
#[inline(always)]
pub(crate) fn decode_here<M: DecodeWhole>(src: &[u8]) -> M::Answer<'_> {
    M::small(src)
}

/// Decodes the input of `finish`, shorter than 64 bytes, in mode `M`.
#[inline(always)]
pub(crate) fn decode_small<M: Mode, F: Stored>(finish: F) -> F::Answer {
    match finish.src().len() {
        0..=16 => decode_sixteens::<M, F, 1>(finish),
        17..=32 => decode_sixteens::<M, F, 2>(finish),
        _ => decode_sixteens::<M, F, 4>(finish),
    }
}

/// [`decode_small`] of input that fits `N` sixteens, out of line, so that each saves its own registers alone.
#[inline(never)]
fn decode_sixteens<M: Mode, F: Stored, const N: usize>(finish: F) -> F::Answer {
    decoder::decode_small::<_, M, F, N>(Neon::new(), finish)
}

/// Decodes the input of `finish`, 64 bytes or more, in which nothing changes before `first`, in mode `M`.
#[inline(never)]
pub(crate) fn decode_long<M: Mode, F: Stored>(finish: F, first: usize) -> F::Answer {
    decoder::decode_long::<_, M, F>(Neon::new(), finish, first)
}

/// Each entry point of the backend beside the dispatch, for the tests and fuzz targets that compare backends.
#[cfg(any(test, pct_fuzzing))]
pub(crate) fn variants() -> Variants {
    let small: EncodeShort = |src, escapes, out| {
        spelled_small(src, escapes, out, stops_small, |src, stops, ascii, spelling, out| {
            by_sixteens!(src.len(), |N| Some(escape_small::<N, { room_for(N) }>(
                src,
                stops,
                ascii,
                spelling,
                out.first_chunk_mut()?
            )))
        })
    };
    let validates: [(&str, Validate); 2] = [("neon_short", |bytes| short_check(validate_short, validate_medium, bytes)), ("neon", validate)];
    Variants {
        find_stops: Vec::from([("neon", find_stop as FindStop)]),
        find_stop_shorts: Vec::from([("neon", find_stop_short as FindStop)]),
        count_stop_shorts: Vec::from([("neon", count_stops_short as CountStops)]),
        count_stops: Vec::from([("neon", count_stops as CountStops)]),
        encodes: Vec::from([("neon", encode as Encode)]),
        encode_shorts: Vec::from([("neon", small)]),
        validates: Vec::from(validates),
    }
}

/// No decoder beside the dispatch, which has one level here.
#[cfg(any(test, pct_fuzzing))]
pub(crate) fn decodes<M: Mode>() -> Vec<(&'static str, Decode)> {
    Vec::new()
}
