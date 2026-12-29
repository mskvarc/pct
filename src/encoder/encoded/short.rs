//! Input shorter than [`scan::SMALL`] bytes with what its scan has found, from which the whole output is built at once.

use crate::{
    encoder::encoded::sink::Sink,
    scan::{self, AsciiBits, HighBytes, Slot, Spelling},
};
#[cfg(feature = "alloc")]
use alloc::{string::String, vec::Vec};
use core::mem::MaybeUninit;

/// Input shorter than [`scan::SMALL`] bytes that is escaped whole.
///
/// Its output is UTF-8. Only [`Short::scan`] makes one, so `stops` is what the scan gave for this very input and
/// escaping, and the escaping then changes every byte that is not in `ascii`, but for non-ASCII bytes that `spelling`
/// keeps, which are those of whole characters.
pub(super) struct Short<'a> {
    /// The input.
    rest: &'a [u8],
    /// What [`scan::stops_small`] gave for it, not 0.
    stops: u64,
    /// The ASCII bytes that stay.
    ascii: AsciiBits,
    /// How to escape the others.
    spelling: Spelling,
}

#[expect(clippy::inline_always, reason = "the class and the spelling must stay constants where the encoder is one")]
impl<'a> Short<'a> {
    /// `rest`, shorter than [`scan::SMALL`] bytes, whose ASCII bytes outside `ascii` are escaped as `spelling` says, or
    /// `None` when every byte stays.
    ///
    /// # Safety
    ///
    /// `rest` is UTF-8, or `spelling` escapes every non-ASCII byte.
    #[expect(unsafe_code, reason = "the output goes to strings without a check")]
    #[inline(always)]
    pub(super) unsafe fn scan(rest: &'a [u8], ascii: AsciiBits, spelling: Spelling) -> Option<Short<'a>> {
        match scan::stops_small(rest, ascii, spelling.high) {
            0 => None,
            stops => Some(Short { rest, stops, ascii, spelling }),
        }
    }

    /// Writes the output of `rest`, as [`scan`](Short::scan) takes it, to `sink`: the copy that the scan makes, or the
    /// escaping in its place where a byte is escaped. `None`, with nothing written, where `sink` has no room for the
    /// copy or the CPU is not known to have such a scan.
    ///
    /// # Safety
    ///
    /// As for [`scan`](Short::scan).
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[expect(unsafe_code, reason = "the output goes to strings without a check")]
    #[inline(always)]
    pub(super) unsafe fn copy<S: Sink>(rest: &'a [u8], ascii: AsciiBits, spelling: Spelling, sink: &mut S) -> Option<Result<(), S::Full>> {
        let stops = scan::copy_small(rest, ascii, spelling.high, &mut sink.room())?;
        if stops != 0 {
            return Some(Short { rest, stops, ascii, spelling }.put(sink));
        }
        // SAFETY: the scan wrote `rest` to the start of the room. Every byte of it stays, so it is ASCII where the
        // spelling escapes every non-ASCII byte, and UTF-8 otherwise, as the caller says.
        unsafe {
            sink.advance(rest.len());
        }
        Some(Ok(()))
    }

    /// The output as a string.
    #[cfg(feature = "alloc")]
    #[inline(always)]
    pub(super) fn into_string(self) -> String {
        let Short { rest, stops, ascii, spelling } = self;
        let output = scan::escape_to_vec(rest, stops, ascii, spelling);
        match spelling.high {
            HighBytes::Stop => {
                #[expect(unsafe_code, reason = "text of ASCII bytes without the UTF-8 check that ASCII never fails")]
                // SAFETY: the spelling keeps no non-ASCII byte, so the output is bytes that stayed, escapes and `+`,
                // all of them ASCII.
                let text = unsafe { String::from_utf8_unchecked(output) };
                text
            }
            HighBytes::Pass => checked_text(output),
        }
    }

    /// Writes the output to `sink`.
    #[inline(always)]
    pub(super) fn put<S: Sink>(self, sink: &mut S) -> Result<(), S::Full> {
        let Short { rest, stops, ascii, spelling } = self;
        #[expect(unsafe_code, reason = "the output goes to strings without a check")]
        // SAFETY: they are the fields of a `Short`.
        unsafe {
            put_escaped(sink, rest, stops, ascii, spelling)
        }
    }
}

/// `output` as text, with U+FFFD for what is none, which a kernel never gives. Out of line, since few encoders keep
/// non-ASCII text.
#[cfg(feature = "alloc")]
#[inline(never)]
fn checked_text(output: Vec<u8>) -> String {
    String::from_utf8(output).unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
}

/// [`Short::put`], out of line, so that text without an escape keeps its caller small, with the fields in registers.
///
/// # Safety
///
/// The arguments are the fields of one [`Short`].
#[expect(unsafe_code, reason = "the output goes to strings without a check")]
#[inline(never)]
unsafe fn put_escaped<S: Sink>(sink: &mut S, rest: &[u8], stops: u64, ascii: AsciiBits, spelling: Spelling) -> Result<(), S::Full> {
    scan::by_sixteens!(rest.len(), |N| {
        // SAFETY: the caller's promise is the same.
        unsafe { put_sixteens::<S, N, { scan::room_for(N) }>(sink, rest, stops, ascii, spelling) }
    })
}

/// [`put_escaped`] of input that fills `N` sixteens: into the sink itself when it has the `ROOM` for all that a kernel
/// stores, and otherwise through a buffer of that size in one piece.
///
/// # Safety
///
/// As for [`put_escaped`].
#[expect(unsafe_code, reason = "the output goes to strings without a check")]
#[inline]
unsafe fn put_sixteens<S: Sink, const N: usize, const ROOM: usize>(
    sink: &mut S,
    rest: &[u8],
    stops: u64,
    ascii: AsciiBits,
    spelling: Spelling,
) -> Result<(), S::Full> {
    if let Some(slot) = sink.room().slot::<ROOM>() {
        let len = scan::escape_small::<N, ROOM>(rest, stops, ascii, spelling, slot);
        // SAFETY: the escaping wrote the first `len` bytes of the room, the whole output of a `Short`, which is UTF-8.
        unsafe {
            sink.advance(len);
        }
        return Ok(());
    }
    let mut out = [MaybeUninit::uninit(); ROOM];
    let len = scan::escape_small::<N, ROOM>(rest, stops, ascii, spelling, Slot::of(&mut out));
    // SAFETY: the escaping wrote the first `len` bytes of `out`.
    let output = unsafe { scan::written(&out, len) };
    if spelling.high == HighBytes::Stop {
        // SAFETY: the spelling keeps no non-ASCII byte, so the output is ASCII.
        unsafe { sink.put_ascii(output) }
    } else {
        sink.put(output)
    }
}
