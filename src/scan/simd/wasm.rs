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
    Room,
    ScanClass,
    Slot,
    Spelling,
    mode::Mode,
    simd::{
        decoder::{self, Stored},
        encoder,
        stops,
        tables::{EIGHTS, FOURS, compaction_of, eight_len, four_len, kept_of},
        validator,
        vector::{BIT, Compact, DecodeLanes, Expand, Lookup, Vector, Words},
        wide::Pair,
    },
};
#[cfg(feature = "alloc")]
use crate::scan::{DecodeWhole, simd::split};
#[cfg(any(test, pct_fuzzing))]
use crate::scan::{
    backends::{CountStops, Decode, Encode, EncodeShort, FindStop, Members, Validate, Variants, fits, short_check, spelled_small},
    room_for,
};
#[cfg(any(feature = "alloc", test))]
use alloc::vec::Vec;
use core::arch::wasm32::{
    i8x16_shuffle,
    i32x4_shuffle,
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
    u8x16_sub_sat,
    u8x16_swizzle,
    u16x8_extadd_pairwise_u8x16,
    u32x4_extadd_pairwise_u16x8,
    u32x4_extract_lane,
    u64x2,
    v128,
    v128_and,
    v128_andnot,
    v128_any_true,
    v128_bitselect,
    v128_load,
    v128_not,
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

    #[inline(always)]
    fn less(self, other: Simd128) -> Simd128 {
        Simd128(u8x16_sub(self.0, other.0))
    }

    #[inline(always)]
    fn total(self) -> usize {
        let pairs = u16x8_extadd_pairwise_u8x16(self.0);
        let fours = u32x4_extadd_pairwise_u16x8(pairs);
        let sum = u32x4_extract_lane::<0>(fours) + u32x4_extract_lane::<1>(fours) + u32x4_extract_lane::<2>(fours) + u32x4_extract_lane::<3>(fours);
        sum as usize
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
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn store_at(self, out: *mut u8) {
        // SAFETY: the caller has sixteen writable bytes from `out` on, and `v128_store` needs no alignment.
        unsafe {
            v128_store(out.cast(), self.0);
        }
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn spell(self, digits: Simd128, kept: u64, out: *mut u8) -> usize {
        // For every four bytes one vector with all that their output is made of: the bytes, their high digits, their
        // low digits and `%`.
        let (high, low) = self.digits(digits);
        let percent = u8x16_splat(b'%');
        let (front, back) = (i32x4_shuffle::<0, 4, 1, 5>(self.0, high.0), i32x4_shuffle::<2, 6, 3, 7>(self.0, high.0));
        let (front_low, back_low) = (i32x4_shuffle::<0, 4, 1, 5>(low.0, percent), i32x4_shuffle::<2, 6, 3, 7>(low.0, percent));
        let fours = [
            i64x2_shuffle::<0, 2>(front, front_low),
            i64x2_shuffle::<1, 3>(front, front_low),
            i64x2_shuffle::<0, 2>(back, back_low),
            i64x2_shuffle::<1, 3>(back, back_low),
        ];
        let [first, second, ..] = kept.to_le_bytes();
        // SAFETY: the caller's promise is the same.
        unsafe { spell_fours(fours, [first & 0x0F, first >> 4, second & 0x0F, second >> 4], out) }
    }

    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    #[inline(always)]
    unsafe fn spell_kept(self, lanes: Simd128, digits: Simd128, kept: u64, out: *mut u8) -> usize {
        // An escaped byte is not needed itself, so its low digit takes its place, and one source holds all that eight
        // bytes spell but the `%`.
        let (high, low) = self.digits(digits);
        let (front, back) = Simd128(v128_bitselect(self.0, low.0, lanes.0)).halves(high);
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
    unsafe fn spell_eight(self, digits: Simd128, kept: u8, out: *mut u8) -> usize {
        let (high, low) = self.digits(digits);
        let front = i32x4_shuffle::<0, 4, 1, 5>(self.0, high.0);
        let front_low = i32x4_shuffle::<0, 4, 1, 5>(low.0, u8x16_splat(b'%'));
        let fours = [i64x2_shuffle::<0, 2>(front, front_low), i64x2_shuffle::<1, 3>(front, front_low)];
        // SAFETY: the caller's promise is the same.
        unsafe { spell_fours(fours, [kept & 0x0F, kept >> 4], out) }
    }
}

/// Writes the output of eight bytes to `out` and returns its length: the entry of [`EIGHTS`] for `kept`, the bytes that
/// stay, picks it from `merged`, each byte or its low digit and all high digits.
///
/// # Safety
///
/// The 32 bytes from `out` on are writable.
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
#[inline(always)]
unsafe fn spell_merged(merged: Simd128, kept: u8, out: *mut u8) -> usize {
    #[expect(clippy::indexing_slicing, reason = "a byte indexes one of the 256 entries")]
    let entry = &EIGHTS.0[usize::from(kept)];
    let [front, back] = entry;
    // The index `0xFF` picks zero, and is the only one above 218 from which this subtraction leaves anything, a `%`.
    let spelled = |order: Simd128| merged.pick(order).or(Simd128(u8x16_sub_sat(order.0, u8x16_splat(0xFF - b'%'))));
    // SAFETY: the caller has 32 writable bytes from `out` on.
    unsafe {
        spelled(merged.load(front)).store_at(out);
    }
    // SAFETY: as above.
    unsafe {
        spelled(merged.load(back)).store_at(out.add(16));
    }
    eight_len(entry)
}

/// Writes the output of `N` groups of four bytes to `out` in order and returns its length. Each of `fours` holds four
/// bytes, their high digits, their low digits and `%`, and its mask marks the bytes that stay.
///
/// # Safety
///
/// The bytes from `out` on that the lanes before the last eight give, and 32 more, are writable.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
unsafe fn spell_fours<const N: usize>(fours: [v128; N], masks: [u8; N], out: *mut u8) -> usize {
    let mut len = 0;
    for (four, mask) in fours.into_iter().zip(masks) {
        let four = Simd128(four);
        #[expect(clippy::indexing_slicing, reason = "four bits index one of the sixteen entries")]
        let order = &FOURS.0[usize::from(mask & 0x0F)];
        let spelled = four.pick(four.load(order));
        // SAFETY: the caller has room for 32 bytes from where the output of the last eight bytes starts. These four are
        // before those or among them, and in the latter case start at most twelve bytes further on.
        unsafe {
            spelled.store_at(out.add(len));
        }
        len += four_len(order);
    }
    len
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

impl Compact for Simd128 {
    #[inline(always)]
    fn compaction(self, dropped: [u8; 2]) -> Simd128 {
        let [front, back] = compaction_of(dropped);
        self.words(front, back)
    }

    #[inline(always)]
    fn digit(self, checks: bool) -> Simd128 {
        let value = self.hex_value();
        // A lane that is no digit is 255, far from the value of any.
        if checks { value.or(Simd128(v128_not(self.hex().0))) } else { value }
    }

    #[inline(always)]
    fn both_digits(first: Simd128, second: Simd128) -> Simd128 {
        Simd128(u8x16_lt(first.or(second).0, u8x16_splat(16)))
    }

    #[inline(always)]
    fn faults(self, first: Simd128, second: Simd128, so_far: Simd128) -> Simd128 {
        so_far.or(Simd128(v128_andnot(self.0, Simd128::both_digits(first, second).0)))
    }

    #[inline(always)]
    fn any_fault(self) -> bool {
        self.any()
    }

    #[expect(unsafe_code, reason = "`v128_load` reads through a pointer")]
    #[inline(always)]
    unsafe fn load_at(self, from: *const u8) -> Simd128 {
        // SAFETY: the caller has sixteen readable bytes from `from` on, and `v128_load` needs no alignment.
        Simd128(unsafe { v128_load(from.cast()) })
    }

    #[inline(always)]
    fn before(self, previous: Simd128) -> Simd128 {
        Simd128(i8x16_shuffle::<15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30>(
            previous.0, self.0,
        ))
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn compact(self, dropped: [u8; 2], out: *mut u8) -> usize {
        let lanes = self.pick(self.compaction(dropped));
        let [len, more] = dropped.map(kept_of);
        // SAFETY: the caller has sixteen writable bytes from `out` on, of which this writes the first eight.
        unsafe {
            v128_store64_lane::<0>(lanes.0, out.cast());
        }
        // SAFETY: the first half gave at most eight bytes, so eight more are writable from the end of its output on.
        unsafe {
            v128_store64_lane::<1>(lanes.0, out.add(len).cast());
        }
        len + more
    }
}

/// The position of the first byte of `hay` that `class` does not pass, or the length of `hay`.
pub(crate) fn find_stop(hay: &[u8], class: &ScanClass) -> usize {
    stops::find_stop(Simd128::new(), hay, class.ascii(), class.high())
}

/// The position of the first byte of `hay`, shorter than 32 bytes, that `class` does not pass, or the length of `hay`.
#[inline]
pub(crate) fn find_stop_short(hay: &[u8], class: &ScanClass) -> usize {
    stops::find_stop_short(Simd128::new(), hay, class.ascii(), class.high())
}

/// [`find_stop_short`] for a class that no caller has as a constant.
#[inline]
pub(crate) fn find_stop_any(hay: &[u8], class: &ScanClass) -> usize {
    find_stop_short(hay, class)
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
pub(crate) fn stops_short(src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    stops::stops_short(Simd128::new(), src, ascii, high)
}

/// [`stops_small`] of 32 to 63 bytes, out of line, so that the short path stays small.
#[inline(never)]
fn stops_medium(src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    stops::stops_medium(Simd128::new(), src, ascii, high)
}

/// Escapes `src`, 32 bytes or more, into `room` as `escapes` says, and returns how many bytes it read and wrote. With
/// `fits` it asks at no step whether there is room.
///
/// # Safety
///
/// `fits` is false, or the output of `src` and [`SLACK`](crate::scan::room::SLACK) bytes more fit `room`.
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
pub(crate) unsafe fn encode(src: &[u8], escapes: &Escapes, room: &mut Room<'_>, fits: bool) -> (usize, usize) {
    // SAFETY: the caller's promise is the same.
    unsafe { encoder::encode(Pair::new(Simd128::new()), src, escapes, room, fits) }
}

/// Escapes the bytes of `src`, which fills `N` sixteens, that `stops` marks, as `spelling` says, into `out`, and
/// returns the length of the output.
pub(crate) fn escape_small<const N: usize, const ROOM: usize>(src: &[u8], stops: u64, _ascii: AsciiBits, spelling: Spelling, out: Slot<'_, ROOM>) -> usize {
    encoder::escape_small::<_, N, ROOM>(Pair::new(Simd128::new()), src, stops, spelling, out)
}

/// Escapes the bytes of `src`, shorter than 64 bytes, that `stops` marks, as `spelling` says, into a new vector.
#[cfg(feature = "alloc")]
#[inline(always)]
pub(crate) fn escape_to_vec(src: &[u8], stops: u64, _ascii: AsciiBits, spelling: Spelling) -> Vec<u8> {
    if src.len() <= 16 {
        escape_one(src, stops, spelling)
    } else {
        escape_more(src, stops, spelling)
    }
}

/// [`escape_to_vec`] of at most sixteen bytes, out of line, so that it saves its own registers alone.
#[cfg(feature = "alloc")]
#[inline(never)]
fn escape_one(src: &[u8], stops: u64, spelling: Spelling) -> Vec<u8> {
    encoder::escape_one(Pair::new(Simd128::new()), src, stops, spelling)
}

/// [`escape_to_vec`] of 17 to 63 bytes, out of line for the same reason.
#[cfg(feature = "alloc")]
#[inline(never)]
fn escape_more(src: &[u8], stops: u64, spelling: Spelling) -> Vec<u8> {
    encoder::escape_more(Pair::new(Simd128::new()), src, stops, spelling)
}

/// Whether the escapes of `bytes`, at most 32 of them, are known to be valid without the full check.
#[inline]
pub(crate) fn surely_valid(bytes: &[u8]) -> bool {
    validator::surely_valid(Simd128::new(), bytes, false)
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

/// Whether every byte of `bytes` that `class` does not pass is known to belong to an escape.
#[inline(never)]
pub(crate) fn members(bytes: &[u8], class: &ScanClass) -> bool {
    validator::members(Simd128::new(), Simd128::new(), bytes, class)
}

/// Whether `bytes`, at most 32 of them, hold nothing that decoding in mode `M` stops at.
#[inline]
pub(crate) fn nothing_to_decode<M: Mode>(bytes: &[u8]) -> bool {
    decoder::nothing_to_decode::<_, M>(Simd128::new(), bytes, !M::STRICT, false)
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
    decoder::decode_long::<_, M, F>(Pair::new(Simd128::new()), finish, first)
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
                Room::of(out).slot()?
            )))
        })
    };
    let kernel: Encode = |src, escapes, room| {
        let fits = fits(src, escapes, room);
        #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
        // SAFETY: `fits` says that the output and the slack fit.
        unsafe {
            encode(src, escapes, room, fits)
        }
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
        encodes: Vec::from([("simd128", kernel)]),
        encode_shorts: Vec::from([("simd128", small)]),
        validates: Vec::from(validates),
        members: Vec::from([("simd128", members as Members)]),
    }
}

/// No decoder beside the dispatch, which has one level here.
#[cfg(any(test, pct_fuzzing))]
pub(crate) fn decodes<M: Mode>() -> Vec<(&'static str, Decode)> {
    Vec::new()
}
