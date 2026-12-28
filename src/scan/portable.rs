//! The portable backend, for targets without a vector backend, for Miri and under `--cfg pct_force_scalar`: the
//! word-at-a-time class scan, and validation, escaping and decoding a byte or a run at a time.

#[cfg(any(test, pct_fuzzing))]
use crate::scan::backends::{CountStops, Decode, Encode, FindStop, Variants, fits};
use crate::scan::{AsciiBits, Escapes, Finish, HighBytes, Room, ScanClass, Slot, Spelling, mode::Mode, scalar};
#[cfg(feature = "alloc")]
use crate::scan::{
    DecodeWhole,
    split::{self, Sequence},
};
#[cfg(any(feature = "alloc", test))]
use alloc::vec::Vec;

/// The position of the first byte of `hay` that `class` does not pass, or the length of `hay`.
pub(crate) fn find_stop(hay: &[u8], class: &ScanClass) -> usize {
    scalar::find_stop_words(hay, class)
}

/// The position of the first byte of `hay`, shorter than [`SHORT`](crate::scan::SHORT) bytes, that `class` does not
/// pass, or the length of `hay`.
#[inline]
pub(crate) fn find_stop_short(hay: &[u8], class: &ScanClass) -> usize {
    scalar::find_stop_words(hay, class)
}

/// [`find_stop_short`] for a class that no caller has as a constant.
#[inline]
pub(crate) fn find_stop_any(hay: &[u8], class: &ScanClass) -> usize {
    find_stop_short(hay, class)
}

/// The number of bytes of `hay` that `class` does not pass.
pub(crate) fn count_stops(hay: &[u8], class: &ScanClass) -> usize {
    scalar::count_stops(hay, class)
}

/// The number of bytes of `hay`, shorter than [`SHORT`](crate::scan::SHORT) bytes, that `class` does not pass.
#[inline]
pub(crate) fn count_stops_short(hay: &[u8], class: &ScanClass) -> usize {
    scalar::count_stops(hay, class)
}

/// Whether the class of the ASCII bytes `ascii` and the treatment `high` of non-ASCII bytes stops at a byte of `src`,
/// shorter than [`SMALL`](crate::scan::SMALL) bytes, as a number that is not 0.
#[inline]
pub(crate) fn stops_small(src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    if src.len() < 4 {
        // They fill no word either, and need no table.
        return scalar::stops_of_few(src, ascii, high);
    }
    u64::from(scalar::find_stop_words(src, &ScanClass::from_ascii(ascii, high)) != src.len())
}

/// Copies `src`, shorter than 64 bytes, to the start of `room` and gives what [`stops_small`] gives for it, or `None`,
/// with nothing written, where `room` is shorter.
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[inline]
pub(crate) fn copy_small(src: &[u8], ascii: AsciiBits, high: HighBytes, room: &mut Room<'_>) -> Option<u64> {
    room.copy(0, src)?;
    Some(stops_small(src, ascii, high))
}

/// [`stops_small`] of fewer than 32 bytes.
#[inline]
pub(crate) fn stops_short(src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    stops_small(src, ascii, high)
}

/// Escapes `src` into `room` as `escapes` says, a byte at a time, and asks at every byte whether there is room.
///
/// # Safety
///
/// None is needed here: the vector backends, which stand in its place, write without a check when `fits` says so.
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
pub(crate) unsafe fn encode(src: &[u8], escapes: &Escapes, room: &mut Room<'_>, _fits: bool) -> (usize, usize) {
    scalar::encode(src, escapes, room)
}

/// Escapes the bytes of `src`, shorter than [`SMALL`](crate::scan::SMALL) bytes, that the class of the ASCII bytes
/// `ascii` does not pass, as `spelling` says, into `out`, a byte at a time, and returns the length of the output.
#[inline]
pub(crate) fn escape_small<const N: usize, const ROOM: usize>(src: &[u8], _stops: u64, ascii: AsciiBits, spelling: Spelling, out: Slot<'_, ROOM>) -> usize {
    scalar::escape_small(src, ascii, spelling, out)
}

/// [`escape_small`] into a new vector.
#[cfg(feature = "alloc")]
#[inline]
pub(crate) fn escape_to_vec(src: &[u8], _stops: u64, ascii: AsciiBits, spelling: Spelling) -> Vec<u8> {
    scalar::escape_to_vec(src, ascii, spelling)
}

/// Whether the escapes of `bytes`, at most 32 of them, are all valid: the full check, which costs little more here than
/// the search for a `%` that it would repeat.
#[inline]
pub(crate) fn surely_valid(bytes: &[u8]) -> bool {
    scalar::validate_short(bytes).is_ok()
}

/// Checks that every `%` of `bytes`, at most 32 of them, starts an escape.
#[inline]
pub(crate) fn validate_short(bytes: &[u8]) -> Result<(), usize> {
    scalar::validate_short(bytes)
}

/// Checks that every `%` of `bytes`, 33 to 63 of them, starts an escape.
pub(crate) fn validate_medium(bytes: &[u8]) -> Result<(), usize> {
    scalar::validate_short(bytes)
}

/// Checks that every `%` of `bytes` starts an escape.
pub(crate) fn validate(bytes: &[u8]) -> Result<(), usize> {
    scalar::validate(bytes)
}

/// Whether every byte of `bytes` that `class` does not pass belongs to an escape, in two passes. A digit that the class
/// does not pass is taken for one that belongs to none.
pub(crate) fn members(bytes: &[u8], class: &ScanClass) -> bool {
    scalar::find_stop_words(bytes, &class.with_byte(b'%')) == bytes.len() && validate(bytes).is_ok()
}

/// Whether `bytes`, at most 32 of them, hold nothing that decoding in mode `M` stops at.
#[inline]
pub(crate) fn nothing_to_decode<M: Mode>(bytes: &[u8]) -> bool {
    if M::PLUS {
        !bytes.iter().any(|&byte| matches!(byte, b'%' | b'+'))
    } else {
        scalar::find_percent(bytes).is_none()
    }
}

/// The splitter of a form, which keeps nothing between the sequences here: each is read a byte at a time.
#[cfg(feature = "alloc")]
#[derive(Clone, Copy)]
pub(crate) struct Splitter;

#[cfg(feature = "alloc")]
impl Splitter {
    /// A splitter for the start of a form.
    pub(crate) const fn new() -> Splitter {
        Splitter
    }
}

/// The first sequence of `rest`, read a byte at a time.
#[cfg(feature = "alloc")]
#[inline]
pub(crate) fn take_sequence(_splitter: &mut Splitter, rest: &[u8]) -> Sequence {
    split::sequence(rest)
}

/// The search that a vector splitter takes past its window counts as used in a build of this backend, which tests it
/// alone.
#[cfg(feature = "alloc")]
const _: fn(&[u8], u8) -> Option<usize> = scalar::find_byte;

/// The places that the vector kernels write to count as used in a build of this backend, which has none.
const _: (Start, SlotStart) = (Room::start, Slot::start);
/// Where a room starts.
type Start = fn(&mut Room<'static>) -> *mut u8;
/// Where a room of a fixed size starts.
type SlotStart = fn(&mut Slot<'static, 1>) -> *mut u8;

/// Decodes `src`, shorter than [`SMALL`](crate::scan::SMALL) bytes, in mode `M`: by its function out of line.
#[cfg(feature = "alloc")]
#[inline]
pub(crate) fn decode_here<M: DecodeWhole>(src: &[u8]) -> M::Answer<'_> {
    M::small(src)
}

/// Decodes the input of `finish`, shorter than [`SMALL`](crate::scan::SMALL) bytes, in mode `M` by runs between escapes.
#[inline]
pub(crate) fn decode_small<M: Mode, F: Finish>(finish: F) -> F::Answer {
    scalar::decode_small::<M, F>(finish)
}

/// Decodes the input of `finish`, [`SMALL`](crate::scan::SMALL) bytes or more, in which nothing changes before `first`,
/// in mode `M` by runs between escapes.
#[inline]
pub(crate) fn decode_long<M: Mode, F: Finish>(finish: F, first: usize) -> F::Answer {
    #[expect(unsafe_code, reason = "a vector takes the length that the decoder gives")]
    // SAFETY: the decoder gives the length of the output that it has written from the start of the room on.
    unsafe {
        finish.in_place(first, scalar::decode::<M>)
    }
}

/// The short scans, which the dispatch reaches only below 32 bytes, as every backend lists its own, for the tests and
/// fuzz targets that compare backends; no other entry point beside the dispatch, which is this backend.
#[cfg(any(test, pct_fuzzing))]
pub(crate) fn variants() -> Variants {
    let kernel: Encode = |src, escapes, room| {
        let fits = fits(src, escapes, room);
        #[expect(unsafe_code, reason = "stands in the place of a kernel that writes through a pointer")]
        // SAFETY: `fits` says that the output and the slack fit.
        unsafe {
            encode(src, escapes, room, fits)
        }
    };
    Variants {
        encodes: Vec::from([("portable", kernel)]),
        find_stop_shorts: Vec::from([("portable", find_stop_short as FindStop)]),
        count_stop_shorts: Vec::from([("portable", count_stops_short as CountStops)]),
        ..Variants::default()
    }
}

/// No decoder beside the dispatch, which is this backend.
#[cfg(any(test, pct_fuzzing))]
pub(crate) fn decodes<M: Mode>() -> Vec<(&'static str, Decode)> {
    Vec::new()
}
