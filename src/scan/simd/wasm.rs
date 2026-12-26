//! The WebAssembly backend, used when the module is compiled with `simd128`.
//!
//! This module compiles only where the target enables SIMD128, as the `cfg_if!` of `scan` requires, so its entry points run
//! the kernels themselves, with no function compiled for the feature in between.
//!
//! A WebAssembly module whose instructions the engine does not support fails validation before it runs, so
//! calling a SIMD128 function is safe even from code compiled without the feature, and only the load and the store,
//! which go through a pointer, need `unsafe`.
#![expect(clippy::inline_always, reason = "vector methods must inline into the functions compiled with SIMD128")]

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
use core::arch::wasm32::{
    i8x16_shuffle,
    i64x2_shuffle,
    u8x16_all_true,
    u8x16_bitmask,
    u8x16_eq,
    u8x16_ge,
    u8x16_lt,
    u8x16_min,
    u8x16_ne,
    u8x16_shl,
    u8x16_shr,
    u8x16_splat,
    u8x16_sub,
    u8x16_swizzle,
    u64x2,
    v128,
    v128_and,
    v128_any_true,
    v128_bitselect,
    v128_load,
    v128_or,
    v128_store,
    v128_store64_lane,
    v128_xor,
};

/// Sixteen bytes in a `v128`.
#[derive(Clone, Copy)]
pub(crate) struct Simd128(v128);

impl Simd128 {
    /// A vector of zeros, the token the kernels start from.
    #[inline]
    fn new() -> Simd128 {
        Simd128(u8x16_splat(0))
    }
}

impl Vector for Simd128 {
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
    fn load(self, chunk: &[u8; 16]) -> Simd128 {
        #[expect(unsafe_code, reason = "`v128_load` reads through a pointer")]
        // SAFETY: the chunk is sixteen readable bytes, and `v128_load` needs no alignment.
        let vector = unsafe { v128_load(chunk.as_ptr().cast()) };
        Simd128(vector)
    }

    #[inline(always)]
    fn splat(self, byte: u8) -> Simd128 {
        Simd128(u8x16_splat(byte))
    }

    #[inline(always)]
    fn eq(self, other: Simd128) -> Simd128 {
        Simd128(u8x16_eq(self.0, other.0))
    }

    #[inline(always)]
    fn or(self, other: Simd128) -> Simd128 {
        Simd128(v128_or(self.0, other.0))
    }

    #[inline(always)]
    fn and(self, other: Simd128) -> Simd128 {
        Simd128(v128_and(self.0, other.0))
    }

    #[inline(always)]
    fn hex(self) -> Simd128 {
        Simd128({
            let digit = u8x16_lt(u8x16_sub(self.0, u8x16_splat(b'0')), u8x16_splat(10));
            let letter = u8x16_lt(u8x16_sub(v128_or(self.0, u8x16_splat(0x20)), u8x16_splat(b'a')), u8x16_splat(6));
            v128_or(digit, letter)
        })
    }

    #[inline(always)]
    fn mask(self) -> u64 {
        u64::from(u8x16_bitmask(self.0))
    }

    #[inline(always)]
    fn all(self) -> bool {
        u8x16_all_true(self.0)
    }

    #[inline(always)]
    fn any(self) -> bool {
        v128_any_true(self.0)
    }
}

impl Lookup for Simd128 {
    #[inline(always)]
    fn tables(self, ascii: AsciiBits) -> (Simd128, Simd128) {
        let [low, high] = ascii.words();
        (self.words(low, high), self.load(&BIT))
    }

    #[inline(always)]
    fn keep(self, bitmap: Simd128, bit: Simd128) -> Simd128 {
        Simd128({
            let bytes = u8x16_swizzle(bitmap.0, u8x16_shr(self.0, 3));
            let bits = u8x16_swizzle(bit.0, v128_and(self.0, u8x16_splat(0x07)));
            u8x16_ne(v128_and(bytes, bits), u8x16_splat(0))
        })
    }

    #[inline(always)]
    fn high(self) -> Simd128 {
        Simd128(u8x16_ge(self.0, u8x16_splat(0x80)))
    }
}

impl Words for Simd128 {
    #[inline(always)]
    fn words(self, low: u64, high: u64) -> Simd128 {
        Simd128(u64x2(low, high))
    }
}

impl Expand for Simd128 {
    #[inline(always)]
    fn xor(self, other: Simd128) -> Simd128 {
        Simd128(v128_xor(self.0, other.0))
    }

    #[inline(always)]
    fn digits(self, table: Simd128) -> (Simd128, Simd128) {
        (
            Simd128(u8x16_swizzle(table.0, u8x16_shr(self.0, 4))),
            Simd128(u8x16_swizzle(table.0, v128_and(self.0, u8x16_splat(0x0F)))),
        )
    }

    #[inline(always)]
    fn halves(self, other: Simd128) -> (Simd128, Simd128) {
        (Simd128(i64x2_shuffle::<0, 2>(self.0, other.0)), Simd128(i64x2_shuffle::<1, 3>(self.0, other.0)))
    }

    #[inline(always)]
    fn pick(self, index: Simd128) -> Simd128 {
        Simd128(u8x16_swizzle(self.0, index.0))
    }

    #[inline(always)]
    fn shuffle(low: Simd128, high: Simd128, index: Simd128) -> Simd128 {
        // `swizzle` gives zero for an index of 16 or more, so the indices 16 to 31 pick nothing from `low`, and after
        // subtracting 16 the indices 0 to 15 wrap past 240 and pick nothing from `high`.
        Simd128(v128_or(
            u8x16_swizzle(low.0, index.0),
            u8x16_swizzle(high.0, u8x16_sub(index.0, u8x16_splat(16))),
        ))
    }

    #[inline(always)]
    fn upper(self) -> Simd128 {
        Simd128(i64x2_shuffle::<1, 1>(self.0, self.0))
    }

    #[inline(always)]
    fn store_low(self, out: &mut [u8; 8]) {
        #[expect(unsafe_code, reason = "`v128_store64_lane` writes through a pointer")]
        // SAFETY: the array is the eight writable bytes that `v128_store64_lane` writes, and it needs no alignment.
        unsafe {
            v128_store64_lane::<0>(self.0, out.as_mut_ptr().cast());
        }
    }

    #[inline(always)]
    fn store(self, out: &mut [u8; 16]) {
        #[expect(unsafe_code, reason = "`v128_store` writes through a pointer")]
        // SAFETY: the array is sixteen writable bytes, and `v128_store` needs no alignment.
        unsafe {
            v128_store(out.as_mut_ptr().cast(), self.0);
        }
    }
}

impl DecodeLanes for Simd128 {
    type Narrow = Simd128;

    #[inline(always)]
    fn narrow(self) -> Simd128 {
        self
    }

    #[inline(always)]
    fn join(self, [narrow, _]: [Simd128; 2]) -> Simd128 {
        narrow
    }

    #[inline(always)]
    fn sixteen(self, _k: usize) -> Simd128 {
        self
    }

    #[inline(always)]
    fn hex_value(self) -> Simd128 {
        // Whichever of the two ranges a digit is not in puts it far above the value the other gives.
        Simd128(u8x16_min(
            u8x16_sub(self.0, u8x16_splat(b'0')),
            u8x16_sub(v128_or(self.0, u8x16_splat(0x20)), u8x16_splat(b'a' - 10)),
        ))
    }

    #[inline(always)]
    fn one_on(self, next: Simd128) -> Simd128 {
        Simd128(i8x16_shuffle::<1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16>(self.0, next.0))
    }

    #[inline(always)]
    fn two_on(self, next: Simd128) -> Simd128 {
        Simd128(i8x16_shuffle::<2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17>(self.0, next.0))
    }

    #[inline(always)]
    fn pack(high: Simd128, low: Simd128) -> Simd128 {
        Simd128(v128_or(u8x16_shl(high.0, 4), low.0))
    }

    #[inline(always)]
    fn select(mask: Simd128, yes: Simd128, no: Simd128) -> Simd128 {
        Simd128(v128_bitselect(yes.0, no.0, mask.0))
    }
}

/// The position of the first byte of `hay` that `class` does not pass, or the length of `hay`.
pub(crate) fn find_stop(hay: &[u8], class: &ScanClass) -> usize {
    stops::find_stop(Simd128::new(), hay, class)
}

/// The position of the first byte of `hay`, shorter than 32 bytes, that `class` does not pass, or the length of `hay`.
#[inline]
pub(crate) fn find_stop_short(hay: &[u8], class: &ScanClass) -> usize {
    stops::find_stop_short(Simd128::new(), hay, class.ascii(), class.high())
}

/// The number of bytes of `hay` that `class` does not pass.
pub(crate) fn count_stops(hay: &[u8], class: &ScanClass) -> usize {
    stops::count_stops(Simd128::new(), hay, class)
}

/// The number of bytes of `hay`, shorter than 32 bytes, that `class` does not pass.
#[inline]
pub(crate) fn count_stops_short(hay: &[u8], class: &ScanClass) -> usize {
    stops::count_stops_short(Simd128::new(), hay, class.ascii(), class.high())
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
    stops::stops_short(Simd128::new(), src, ascii, high)
}

/// [`stops_small`] of 32 to 63 bytes, out of line, so that the short path stays small.
#[inline(never)]
fn stops_medium(src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    stops::stops_medium(Simd128::new(), src, ascii, high)
}

/// Escapes `src` into `out` as `escapes` says, sixteen bytes at a time and the end of the input too, and returns how
/// many bytes it read and wrote.
pub(crate) fn encode(src: &[u8], escapes: &Escapes, out: &mut [u8]) -> (usize, usize) {
    encoder::encode(Simd128::new(), src, escapes, out)
}

/// Escapes the bytes of `src`, which fills `N` sixteens, that `stops` marks, as `spelling` says, into `out`, and
/// returns the length of the output.
pub(crate) fn escape_small<const N: usize, const ROOM: usize>(src: &[u8], stops: u64, _ascii: AsciiBits, spelling: Spelling, out: &mut [u8; ROOM]) -> usize {
    encoder::escape_small::<_, N, ROOM>(Simd128::new(), src, stops, spelling, out)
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
    encoder::escape_one(Simd128::new(), src, stops, spelling)
}

/// [`escape_to_string`] of 17 to 63 bytes, out of line for the same reason.
#[cfg(feature = "alloc")]
#[inline(never)]
fn escape_more(src: &[u8], stops: u64, spelling: Spelling) -> String {
    encoder::escape_more(Simd128::new(), src, stops, spelling)
}

/// Whether the escapes of `bytes`, at most 32 of them, are known to be valid without the full check.
#[inline]
pub(crate) fn surely_valid(bytes: &[u8]) -> bool {
    validator::surely_valid(Simd128::new(), bytes)
}

/// Checks that every `%` of `bytes`, at most 32 of them, starts an escape.
#[inline]
pub(crate) fn validate_short(bytes: &[u8]) -> Result<(), usize> {
    validator::validate_short(Simd128::new(), bytes)
}

/// Checks that every `%` of `bytes`, 33 to 63 of them, starts an escape.
pub(crate) fn validate_medium(bytes: &[u8]) -> Result<(), usize> {
    validator::validate_medium(Simd128::new(), bytes)
}

/// Checks that every `%` of `bytes` starts an escape.
pub(crate) fn validate(bytes: &[u8]) -> Result<(), usize> {
    validator::validate(Simd128::new(), bytes)
}

/// Whether `bytes`, at most 32 of them, hold nothing that decoding in mode `M` stops at.
#[inline]
pub(crate) fn nothing_to_decode<M: Mode>(bytes: &[u8]) -> bool {
    decoder::nothing_to_decode::<_, M>(Simd128::new(), bytes)
}

/// The marks of the first 64 bytes of the form `rest`, for its splitter. Out of line: one call serves every pair of
/// the window, and the kernel stays out of each loop over the pairs of a form.
#[cfg(feature = "alloc")]
#[inline(never)]
pub(crate) fn split_window(rest: &[u8]) -> Splitter {
    split::window(Simd128::new(), rest)
}

/// Decodes `src`, shorter than 64 bytes, in mode `M`: by its function out of line.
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
    decoder::decode_small::<_, M, F, N>(Simd128::new(), finish)
}

/// Decodes the input of `finish`, 64 bytes or more, in which nothing changes before `first`, in mode `M`.
#[inline(never)]
pub(crate) fn decode_long<M: Mode, F: Stored>(finish: F, first: usize) -> F::Answer {
    decoder::decode_long::<_, M, F>(Simd128::new(), finish, first)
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
    let validates: [(&str, Validate); 2] = [
        ("simd128_short", |bytes| short_check(validate_short, validate_medium, bytes)),
        ("simd128", validate),
    ];
    Variants {
        find_stops: Vec::from([("simd128", find_stop as FindStop)]),
        find_stop_shorts: Vec::from([("simd128", find_stop_short as FindStop)]),
        count_stop_shorts: Vec::from([("simd128", count_stops_short as CountStops)]),
        count_stops: Vec::from([("simd128", count_stops as CountStops)]),
        encodes: Vec::from([("simd128", encode as Encode)]),
        encode_shorts: Vec::from([("simd128", small)]),
        validates: Vec::from(validates),
    }
}

/// No decoder beside the dispatch, which has one level here.
#[cfg(any(test, pct_fuzzing))]
pub(crate) fn decodes<M: Mode>() -> Vec<(&'static str, Decode)> {
    Vec::new()
}
