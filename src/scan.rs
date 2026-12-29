//! The scanners behind encoding, validation and decoding, one entry point per operation.
//!
//! A class tests each byte against a 128-bit bitmap of the ASCII bytes and one rule for the rest; a vector looks the
//! bitmap up by `byte >> 3`, so every set uses the same kernels and nothing is derived from it. Escaping writes the
//! output of eight bytes at a time, or of four, through shuffles picked by the mask of the bytes that stay, and
//! decoding compacts eight bytes at a time the same way, so neither branches on what eight bytes hold. Long input goes
//! through both 32 bytes a step, with a loop of its own for text that needs no change and, on a CPU with the
//! instructions for it, one for escapes that follow one another.
//!
//! Input shorter than [`SMALL`] bytes is up to four vectors, of overlapping loads or of two overlapping words, with no
//! loop over the input. Each of its bytes is tested once: the scan that says whether a byte needs an escape gives the
//! mask that the escaping takes, and a decoder checks, decodes and builds the answer in one call. Longer input runs the
//! backend's loops, which write to the caller's memory or a new vector's at once. The `%` search reads up to 160 bytes
//! inline and hands longer input to `memchr`. What a decoding answers for input that nothing changes, by far the most,
//! is found where it is called.
//!
//! The vector backends live in `simd`: NEON on little-endian AArch64, whose lanes are the bytes in memory order as the
//! masks assume, SSSE3 or AVX2 on x86 with the shuffle, SSE2 there with compares and copies in its place, and SIMD128 on
//! WebAssembly when the module enables it. Every other target, Miri and `--cfg pct_force_scalar` take the byte and word
//! loops of `portable`, but Miri takes the x86 kernels under `--cfg pct_miri_simd`, for the levels that the target
//! enables. The `cfg_if!` below is the one place that names the targets of each.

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

#[cfg(any(test, pct_fuzzing))]
pub(crate) mod backends;
mod class;
mod escapes;
mod finish;
pub(crate) mod mode;
#[cfg(feature = "alloc")]
mod owned;
pub(crate) mod room;
pub(crate) mod scalar;
mod sink;
#[cfg(feature = "alloc")]
pub(crate) mod split;
#[cfg(feature = "alloc")]
mod whole;

cfg_if! {
    if #[cfg(all(
        not(any(all(miri, not(pct_miri_simd)), pct_force_scalar)),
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
pub(crate) use crate::scan::{
    backend::{Splitter, take_sequence},
    whole::{DecodeWhole, decode, decode_onto},
};
pub(crate) use crate::scan::{
    class::{AsciiBits, HighBytes, ScanClass},
    escapes::{Escapes, Spelling},
    finish::{Filled, Finish},
    room::{Room, Slot},
    sink::{NoRoom, SliceSink, copy_into},
};
use crate::{
    Error,
    ErrorKind,
    scan::{finish::Slice, mode::Mode, room::SLACK},
};
#[cfg(feature = "alloc")]
use alloc::vec::Vec;
use core::{mem::MaybeUninit, slice};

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
/// since it stores the output of eight bytes as 32 bytes at most whatever its length.
///
/// The room is part of the output's type, so that a kernel has the checks of one length alone, and each number of
/// sixteens has its own, so that a slice with little room to spare still takes short output directly.
pub(crate) const fn room_for(vectors: usize) -> usize {
    48 * vectors + 8
}

/// What the bytes of `src`, shorter than [`SMALL`] bytes, need of [`escape_small`] and [`escape_to_vec`]: 0 when the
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

/// Copies `src`, shorter than [`SMALL`] bytes, to the start of `room` and gives what [`stops_small`] gives for it, in
/// one call. `None`, with nothing written, where `room` is shorter or the CPU is not known to run a kernel for that.
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[expect(clippy::inline_always, reason = "as for `stops_small`")]
#[inline(always)]
pub(crate) fn copy_small(src: &[u8], ascii: AsciiBits, high: HighBytes, room: &mut Room<'_>) -> Option<u64> {
    backend::copy_small(src, ascii, high, room)
}

/// Escapes the bytes of `src`, which fills `N` sixteens and has fewer than [`SMALL`] bytes, that the class of the ASCII
/// bytes `ascii` does not pass, as `spelling` says, into `out`, and returns the length of the output, whose bytes it
/// has all written. `stops` is what [`stops_small`] gave for `src`, not 0, and `ROOM` is [`room_for`] of `N`.
#[inline]
pub(crate) fn escape_small<const N: usize, const ROOM: usize>(src: &[u8], stops: u64, ascii: AsciiBits, spelling: Spelling, out: Slot<'_, ROOM>) -> usize {
    const { assert!(ROOM == room_for(N), "the room is that of the number of vectors") };
    debug_assert!(src.len() <= 16 * N, "{} bytes for {N} sixteens", src.len());
    backend::escape_small::<N, ROOM>(src, stops, ascii, spelling, out)
}

/// [`escape_small`] into a new vector, which is built where the escaping ends, for input of any length below [`SMALL`].
#[cfg(feature = "alloc")]
#[expect(clippy::inline_always, reason = "as for `stops_small`")]
#[inline(always)]
pub(crate) fn escape_to_vec(src: &[u8], stops: u64, ascii: AsciiBits, spelling: Spelling) -> Vec<u8> {
    backend::escape_to_vec(src, stops, ascii, spelling)
}

/// The position of the first byte of `hay` that `class` does not pass, or the length of `hay`.
#[inline]
pub(crate) fn find_stop(hay: &[u8], class: &ScanClass) -> usize {
    if hay.len() < SHORT {
        backend::find_stop_short(hay, class)
    } else {
        find_stop_long(hay, class.ascii(), class.high())
    }
}

/// [`find_stop`] for a class that no caller has as a constant. The kernel for short input is another one, so that the
/// compiler can build the class of a program with a single one into that of `find_stop`.
#[inline(never)]
pub(crate) fn find_stop_any(hay: &[u8], class: &ScanClass) -> usize {
    if hay.len() < SHORT {
        backend::find_stop_any(hay, class)
    } else {
        find_stop_long(hay, class.ascii(), class.high())
    }
}

/// The backend's class scan, for input of at least [`SHORT`] bytes, kept out of line for the reason
/// [`validate_blocks`] gives. The encoder calls the class scan once per run, so an inlined kernel would cost every run
/// between escapes its registers. The class goes by value, so that a caller whose class is a constant stores nothing.
#[inline(never)]
fn find_stop_long(hay: &[u8], ascii: AsciiBits, high: HighBytes) -> usize {
    backend::find_stop(hay, &ScanClass::from_ascii(ascii, high))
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

/// Escapes `src` into `room`, as `escapes` says, and returns how many bytes it read and wrote: the whole of `src`, or
/// what comes before the first step whose stores `room` might not hold. [`TAIL`] bytes hold those of any step.
#[inline(never)]
pub(crate) fn encode(src: &[u8], escapes: &Escapes, room: &mut Room<'_>) -> (usize, usize) {
    if src.len() < SHORT {
        return encode_short(src, escapes, room);
    }
    #[expect(unsafe_code, reason = "the kernel writes through pointers without a check when it is told that the output fits")]
    // SAFETY: it is not told so.
    unsafe {
        backend::encode(src, escapes, room, false)
    }
}

/// [`encode`] of fewer than [`SHORT`] bytes, all of them or none.
fn encode_short(src: &[u8], escapes: &Escapes, room: &mut Room<'_>) -> (usize, usize) {
    let (ascii, spelling) = escapes.short();
    let stops = backend::stops_short(src, ascii, spelling.high);
    let copied = if stops == 0 {
        room.copy(0, src)
    } else {
        by_sixteens!(src.len(), |N| copy_escaped::<N, { room_for(N) }>(src, stops, ascii, spelling, room))
    };
    match copied {
        Some(len) => (src.len(), len),
        None => (0, 0),
    }
}

/// [`escape_small`] through a buffer into `room`; the length of the output, or `None` when it does not fit.
#[inline]
fn copy_escaped<const N: usize, const ROOM: usize>(src: &[u8], stops: u64, ascii: AsciiBits, spelling: Spelling, room: &mut Room<'_>) -> Option<usize> {
    let mut out = [MaybeUninit::uninit(); ROOM];
    let len = escape_small::<N, ROOM>(src, stops, ascii, spelling, Slot::of(&mut out));
    #[expect(unsafe_code, reason = "the escaping says how many bytes it wrote")]
    // SAFETY: the escaping wrote the first `len` bytes of `out`.
    let output = unsafe { written(&out, len) };
    room.copy(0, output)
}

/// Escapes the whole of `src`, of which the first `run` bytes are known to stay as they are, into `room`, as `escapes`
/// says, and returns the length of the output, or `None` when it does not fit; what `room` then holds is unspecified.
///
/// The kernel stops before a step whose stores might not fit. At most a step's room is then left, so the rest of the
/// input has either no more bytes than that or an output that does not fit, and goes through a buffer.
pub(crate) fn encode_whole(src: &[u8], run: usize, escapes: &Escapes, room: &mut Room<'_>) -> Option<usize> {
    let (start, rest) = src.split_at_checked(run)?;
    let mut len = room.copy(0, start)?;
    let (read, wrote) = encode(rest, escapes, &mut room.past(len));
    len += wrote;
    let rest = rest.get(read..).unwrap_or_default();
    if rest.is_empty() {
        return Some(len);
    }
    if rest.len() > room.len() - len {
        return None;
    }
    let mut out = [MaybeUninit::uninit(); 3 * TAIL + SLACK];
    let mut buffer = Room::buffer(&mut out);
    let (mut at, mut filled) = (0, 0);
    while let Some(rest) = rest.get(at..).filter(|rest| !rest.is_empty()) {
        let (read, wrote) = encode(rest, escapes, &mut buffer.past(filled));
        debug_assert!(read > 0, "a buffer for {TAIL} bytes did not take {} of them", rest.len());
        if read == 0 {
            return None;
        }
        at += read;
        filled += wrote;
    }
    #[expect(unsafe_code, reason = "the escaping says how many bytes it wrote")]
    // SAFETY: the escaping wrote the first `filled` bytes of `out`.
    let output = unsafe { written(&out, filled) };
    room.copy(len, output)
}

/// More than the bytes of input that [`encode_whole`] can have left: a backend asks for no more room before a step,
/// which the escaping of the vector backends checks when it is compiled.
const TAIL: usize = 104;

/// The length of the longest output of `len` bytes, three for each, or `usize::MAX` when it would not fit a `usize`, as
/// it may not where that has 32 bits.
#[cfg(feature = "alloc")]
const fn longest_output(len: usize) -> usize {
    len.saturating_mul(3)
}

/// The room that a kernel needs that writes `output` bytes after `copied` ones without a check. It ends at
/// `usize::MAX`, which no vector can have, where a sum that starts again at 0 would let the kernel write past a small
/// one.
#[cfg(feature = "alloc")]
const fn capacity_for(copied: usize, output: usize) -> usize {
    output.saturating_add(copied).saturating_add(SLACK)
}

/// Escapes the whole of `src`, of which the first `run` bytes are known to stay as they are, to the end of `out`, as
/// `escapes` says.
///
/// `out` grows once, to the output, whose length is counted first, and the kernel writes it in place. A count reads the
/// input several times as fast as the kernel, and what it saves is the copy of a buffer or of a string that grows. An
/// `out` that has room for the output and no more, as one made for its length has, stays where it is.
#[cfg(feature = "alloc")]
pub(crate) fn encode_onto(src: &[u8], run: usize, escapes: &Escapes, out: &mut Vec<u8>) {
    let (start, rest) = src.split_at_checked(run).unwrap_or((&[], src));
    let spare = out.capacity() - out.len();
    if spare < capacity_for(start.len(), longest_output(rest.len())) {
        let output = escapes.output_len(rest);
        if spare < capacity_for(start.len(), output) && spare >= output.saturating_add(start.len()) {
            // The slack alone is missing, without which the kernel asks before each step.
            let written = encode_whole(src, run, escapes, &mut Room::spare(out));
            debug_assert!(written.is_some(), "an output that fits was refused");
            #[expect(unsafe_code, reason = "a kernel wrote the bytes past the length of the vector")]
            // SAFETY: the escaping wrote the first bytes of the spare capacity, as many as it says, or none.
            unsafe {
                out.set_len(out.len() + written.unwrap_or_default());
            }
            return;
        }
        let len = capacity_for(start.len(), output);
        // An empty vector is made anew, which takes fewer steps than one that grows.
        if out.capacity() == 0 {
            *out = Vec::with_capacity(len);
        } else {
            out.reserve(len);
        }
    }
    out.extend_from_slice(start);
    let mut room = Room::spare(out);
    let (read, wrote) = if rest.len() < SHORT {
        encode_short(rest, escapes, &mut room)
    } else {
        #[expect(unsafe_code, reason = "the kernel writes through pointers without a check, since the output fits")]
        // SAFETY: there is room for three bytes for each of `rest`, the most that a byte gives, or for the length
        // counted for this very input and these escapes, and for the slack.
        unsafe {
            backend::encode(rest, escapes, &mut room, true)
        }
    };
    debug_assert_eq!(read, rest.len(), "the kernel left input for which there was room");
    #[expect(unsafe_code, reason = "a kernel wrote the bytes past the length of the vector")]
    // SAFETY: the kernel wrote the first `wrote` bytes of the spare capacity.
    unsafe {
        out.set_len(out.len() + wrote);
    }
}

/// The first `len` bytes of `out`.
///
/// # Safety
///
/// They are initialised.
#[inline]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
pub(crate) unsafe fn written(out: &[MaybeUninit<u8>], len: usize) -> &[u8] {
    let bytes = out.get(..len).unwrap_or_default();
    // SAFETY: the caller says that they are initialised, and `MaybeUninit<u8>` has the layout of `u8`.
    unsafe { slice::from_raw_parts(bytes.as_ptr().cast(), bytes.len()) }
}

/// The position of the first `%` of `bytes`: inline for short input, by `memchr` for long input.
#[inline]
pub(crate) fn find_percent(bytes: &[u8]) -> Option<usize> {
    scalar::find_percent(bytes)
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

/// Whether every byte of `bytes` that `class` does not pass is a `%` that starts an escape or a digit of one, in one
/// pass where a kernel can. `false` also stands for not knowing: where no kernel of the backend looks a class up, where
/// the class passes some non-ASCII characters alone, and for fewer than four bytes. The caller then looks at each byte
/// that it does not pass.
pub(crate) fn members(bytes: &[u8], class: &ScanClass) -> bool {
    backend::members(bytes, class)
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

/// Decodes the whole of `bytes` in mode `M` into `out`, of which it writes the output and no more where `WHOLE` says
/// so. Without room for the output, what it then holds is unspecified.
#[inline]
pub(crate) fn decode_into<M: Mode, const WHOLE: bool>(bytes: &[u8], out: Room<'_>) -> Filled {
    // What answers for input that nothing changes comes before anything that only a change needs.
    if short_and_unchanged::<M>(bytes) {
        return Slice::<WHOLE>::new(bytes, out).unchanged();
    }
    let answer = Slice::<WHOLE>::new(bytes, out);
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
