//! The scanners behind encoding, validation and decoding, one entry point per operation.
//!
//! A class tests each byte against a 128-bit bitmap of the ASCII bytes and one rule for the rest; a vector looks the
//! bitmap up by `byte >> 3`, so every set uses the same kernels and nothing is derived from it. Escaping writes eight
//! bytes at a time through shuffles picked by the mask of escaped bytes, and decoding compacts eight bytes at a time the
//! same way, so neither branches on what a block holds.
//!
//! Input shorter than [`SMALL`] bytes is up to four vectors, of overlapping loads or of two overlapping words, with no
//! loop over the input. Each of its bytes is tested once: the scan that says whether a byte needs an escape gives the
//! mask that the escaping takes, and a decoder checks, decodes and builds the answer in one call. Longer input runs the
//! backend's loops. The `%` search reads up to 160 bytes inline and hands longer input to `memchr`. What a decoding
//! answers for input that nothing changes, by far the most, is found where it is called.
//!
//! The vector backends live in `simd`: NEON on little-endian AArch64, whose lanes are the bytes in memory order as
//! the masks assume, SSSE3 or AVX2 on x86 with the shuffle, SSE2 there for validation and decoding by blocks, and
//! SIMD128 on WebAssembly when the module enables it. Every other target, Miri and `--cfg pct_force_scalar` take the
//! byte and word loops of `portable`. The `cfg_if!` below is the one place that names the targets of each.

/// Expands to the items of the first block in a build that meets the condition and to those of the second in any other.
///
/// It takes the syntax of the `cfg-if` crate, of which it is the one case needed here, and its name: `rustfmt` follows a
/// module declared inside a macro of this name, and of no other.
macro_rules! cfg_if {
    (if #[cfg $condition:tt] { $($with:item)* } else { $($without:item)* }) => {
        $(#[cfg $condition] $with)*
        $(#[cfg(not $condition)] $without)*
    };
}

/// Runs `$call` for `$len` bytes, fewer than [`SMALL`], with the number of sixteens that they fill as the constant `$n`.
macro_rules! by_sixteens {
    ($len:expr, |$n:ident| $call:expr) => {
        match $len {
            0..=16 => {
                const $n: usize = 1;
                $call
            }
            17..=32 => {
                const $n: usize = 2;
                $call
            }
            33..=48 => {
                const $n: usize = 3;
                $call
            }
            _ => {
                const $n: usize = 4;
                $call
            }
        }
    };
}
pub(crate) use by_sixteens;

#[cfg(any(test, feature = "_fuzzing"))]
pub(crate) mod backends;
mod class;
mod escapes;
mod finish;
pub(crate) mod mode;
#[cfg(feature = "alloc")]
mod owned;
pub(crate) mod scalar;
mod sink;
#[cfg(feature = "alloc")]
mod whole;

cfg_if! {
    if #[cfg(all(
        not(any(miri, pct_force_scalar)),
        any(
            all(target_arch = "aarch64", target_feature = "neon", target_endian = "little"),
            all(any(target_arch = "x86", target_arch = "x86_64"), target_feature = "sse2"),
            all(target_arch = "wasm32", target_feature = "simd128"),
        )
    ))] {
        /// The vector backends and the kernels they share.
        mod simd;
        /// The backend this build uses: the class scans, escaping, validation and decoding.
        use crate::scan::simd::backend;
    } else {
        /// The portable backend.
        mod portable;
        /// The backend this build uses: the class scans, escaping, validation and decoding.
        use crate::scan::portable as backend;
    }
}

#[cfg(feature = "alloc")]
pub(crate) use crate::scan::whole::{DecodeWhole, decode, decode_onto};
pub(crate) use crate::scan::{
    class::{AsciiBits, HighBytes, ScanClass},
    escapes::{Escapes, Spelling},
    finish::{Filled, Finish},
    sink::{NoRoom, SliceSink, copy_into},
};
use crate::{
    Error,
    ErrorKind,
    scan::{finish::Slice, mode::Mode},
};
#[cfg(feature = "alloc")]
use alloc::string::String;

/// Below this length the class scan and the stop count read their input in one or two overlapping vectors, with no loop
/// and one call.
pub(crate) const SHORT: usize = 32;

/// Up to this length, what two vectors of sixteen bytes hold, a test at the call site asks whether a text is valid or
/// stays as it is, and one check reads the whole input.
pub(crate) const TWO_VECTORS: usize = 32;

/// Below this length escaping, validation and decoding read their input in at most four vectors, with no loop over the
/// input: the output of a whole component in one step. From here they search for the first `%` and run the backends'
/// loops, whose setup then pays.
pub(crate) const SMALL: usize = 64;

/// The most that a kernel stores for the output of `vectors` sixteens of input: 48 bytes for each, and eight more,
/// since it stores the output of eight bytes as 32 bytes whatever its length.
///
/// The room is the type of the output's array, so that a kernel has the checks of one length alone, and each number of
/// sixteens has its own, so that short input does not pay for zeroing a buffer with the room of longer input.
pub(crate) const fn room_for(vectors: usize) -> usize {
    48 * vectors + 8
}

/// What the bytes of `src`, shorter than [`SMALL`] bytes, need of [`escape_small`] and [`escape_to_string`]: 0 when the
/// class of the ASCII bytes `ascii` and the treatment `high` of non-ASCII bytes passes every one. Otherwise the vector
/// backends give the bytes it does not pass as one bit each from bit 0 on, so that the escaping tests none again, and the
/// scalar loops, whose escaping tests each byte as it writes it, only that there are some.
///
/// The class goes by value, in registers, so that a caller whose encoder is a constant builds nothing in memory for the
/// call.
#[expect(
    clippy::inline_always,
    reason = "a hint is not enough: with two call sites it stays out of line, and a constant class goes through memory"
)]
#[inline(always)]
pub(crate) fn stops_small(src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    backend::stops_small(src, ascii, high)
}

/// Escapes the bytes of `src`, which fills `N` sixteens and has fewer than [`SMALL`] bytes, that the class of the ASCII
/// bytes `ascii` does not pass, as `spelling` says, into `out`, and returns the length of the output. `stops` is what
/// [`stops_small`] gave for `src`, not 0, and `ROOM` is [`room_for`] of `N`.
#[inline]
pub(crate) fn escape_small<const N: usize, const ROOM: usize>(src: &[u8], stops: u64, ascii: AsciiBits, spelling: Spelling, out: &mut [u8; ROOM]) -> usize {
    const { assert!(ROOM == room_for(N), "the room is that of the number of vectors") };
    debug_assert!(src.len() <= 16 * N, "{} bytes for {N} sixteens", src.len());
    backend::escape_small::<N, ROOM>(src, stops, ascii, spelling, out)
}

/// [`escape_small`] into a new string, which is built where the escaping ends, for input of any length below [`SMALL`].
#[cfg(feature = "alloc")]
#[expect(clippy::inline_always, reason = "as for `stops_small`")]
#[inline(always)]
pub(crate) fn escape_to_string(src: &[u8], stops: u64, ascii: AsciiBits, spelling: Spelling) -> String {
    backend::escape_to_string(src, stops, ascii, spelling)
}

/// The position of the first byte of `hay` that `class` does not pass, or the length of `hay`.
#[inline]
pub(crate) fn find_stop(hay: &[u8], class: &ScanClass) -> usize {
    if hay.len() < SHORT {
        backend::find_stop_short(hay, class)
    } else {
        find_stop_long(hay, class)
    }
}

/// The backend's class scan, for input of at least [`SHORT`] bytes, kept out of line for the reason
/// [`validate_blocks`] gives. The encoder calls the class scan once per run, so an inlined kernel would cost every run
/// between escapes its registers.
#[inline(never)]
fn find_stop_long(hay: &[u8], class: &ScanClass) -> usize {
    backend::find_stop(hay, class)
}

/// The number of bytes of `hay` that `class` does not pass: inline below [`SHORT`] bytes, as [`find_stop`] is, so that
/// a constant class stays in registers, and out of line from there.
#[inline]
pub(crate) fn count_stops(hay: &[u8], class: &ScanClass) -> usize {
    if hay.len() < SHORT {
        backend::count_stops_short(hay, class)
    } else {
        count_stops_long(hay, class)
    }
}

/// The backend's count of stops, for input of at least [`SHORT`] bytes, kept out of line as the class scan's is.
#[inline(never)]
fn count_stops_long(hay: &[u8], class: &ScanClass) -> usize {
    backend::count_stops(hay, class)
}

/// Escapes `src` into `out`, as `escapes` says, and returns how many bytes it read and wrote. `src` may start with bytes
/// that stay as they are: the encoder passes on the runs shorter than sixteen bytes that it does not copy itself.
///
/// It stops when `out` runs out of room, which 64 bytes of room never do before the first byte, and may stop early at
/// a run that needs no escape, which the caller copies faster than this writes it: a vector kernel after three
/// sixteen-byte chunks in a row that needed none, the scalar loop after one such chunk past the first. A vector kernel
/// escapes the input sixteen bytes at a time, its end included, except input shorter than four bytes; the SSE2 level
/// and the portable build escape with the scalar loop. Whatever the backend leaves short of sixteen bytes goes to the
/// scalar loop here.
#[inline(never)]
pub(crate) fn encode(src: &[u8], escapes: &Escapes, out: &mut [u8]) -> (usize, usize) {
    let (read, written) = backend::encode(src, escapes, out);
    match (src.get(read..), out.get_mut(written..)) {
        (Some(tail), Some(room)) if !tail.is_empty() && tail.len() < 16 => {
            let (more, wrote) = scalar::encode(tail, escapes, room);
            (read + more, written + wrote)
        }
        _ => (read, written),
    }
}

/// The position of the first `%` of `bytes`: inline for short input, by `memchr` for long input.
#[inline]
pub(crate) fn find_percent(bytes: &[u8]) -> Option<usize> {
    scalar::find_percent(bytes)
}

/// The position of the first `needle` of `bytes`: inline for short input, by `memchr` for long input.
#[cfg(feature = "alloc")]
#[inline]
pub(crate) fn find_byte(bytes: &[u8], needle: u8) -> Option<usize> {
    scalar::find_byte(bytes, needle)
}

/// Checks that every `%` of `bytes` is followed by two hex digits. The error is at the first `%` that is not.
///
/// Short text is mostly answered where this is called, by a check that knows some valid text and leaves the rest to
/// [`check`].
#[expect(clippy::inline_always, reason = "the answer is wanted where it is asked")]
#[inline(always)]
pub(crate) fn validate(bytes: &[u8]) -> Result<(), Error> {
    if bytes.len() <= TWO_VECTORS && backend::surely_valid(bytes) {
        Ok(())
    } else {
        check(bytes)
    }
}

/// [`validate`] of input of any length, out of line.
#[inline(never)]
fn check(bytes: &[u8]) -> Result<(), Error> {
    find_fault(bytes).map_err(|at| Error::new(ErrorKind::InvalidEscape, at))
}

/// Checks that every `%` of `bytes` is followed by two hex digits. The error is the position of the first `%` that is
/// not.
#[inline]
fn find_fault(bytes: &[u8]) -> Result<(), usize> {
    // Short input is checked whole: from the first `%` on, the length of the rest would pick the code, and that length
    // changes with every input, where the length of the input itself often does not.
    if bytes.len() <= TWO_VECTORS {
        return backend::validate_short(bytes);
    }
    if bytes.len() < SMALL {
        return validate_medium(bytes);
    }
    // Text before the first `%` has nothing to check, and the search skips it faster than the blocks read it, which
    // matters most for input without a `%`, the most common.
    let Some(first) = scalar::find_percent(bytes) else {
        return Ok(());
    };
    let start = first & !63;
    validate_blocks(bytes.get(start..).unwrap_or_default()).map_err(|at| start + at)
}

/// The backend's check of input of 33 to 63 bytes, out of line, so that the short path stays small.
#[inline(never)]
fn validate_medium(bytes: &[u8]) -> Result<(), usize> {
    backend::validate_medium(bytes)
}

/// The backend's check of input of any length, for input of [`SMALL`] bytes or more from the block of 64 bytes on that
/// holds the first `%`.
///
/// Out of line for the short path too: a kernel whose feature the target enables, such as SSE2 on x86-64 or NEON on
/// AArch64, would otherwise inline into [`check`] and cost that path its registers.
#[inline(never)]
fn validate_blocks(bytes: &[u8]) -> Result<(), usize> {
    backend::validate(bytes)
}

/// Whether `bytes` are few enough for the answer to be worth having inline, at most [`TWO_VECTORS`], and hold nothing
/// that decoding in mode `M` stops at. `false` says nothing of longer input.
///
/// [`validate`] starts with the same question, so that a decoding right after it reads the answer that is there.
#[expect(clippy::inline_always, reason = "the answer is wanted where it is asked")]
#[inline(always)]
fn short_and_unchanged<M: Mode>(bytes: &[u8]) -> bool {
    bytes.len() <= TWO_VECTORS && backend::nothing_to_decode::<M>(bytes)
}

/// Decodes the whole of `bytes` in mode `M` into `out`, which keeps what it holds past the output. Without room for the
/// output, what it then holds is unspecified.
#[inline]
pub(crate) fn decode_into<M: Mode>(bytes: &[u8], out: &mut [u8]) -> Filled {
    let answer = Slice::new(bytes, out);
    // What answers for input that nothing changes comes before anything that only a change needs.
    if short_and_unchanged::<M>(bytes) {
        return answer.unchanged();
    }
    if bytes.len() < SMALL {
        return backend::decode_small::<M, _>(answer);
    }
    match scalar::first_change::<M>(bytes) {
        Some(first) => backend::decode_long::<M, _>(answer, first),
        None => answer.unchanged(),
    }
}

#[cfg(test)]
mod tests;
