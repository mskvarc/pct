//! Where the output of an encoder goes: a string, a caller's slice, a formatter or a count.

use crate::{
    encoder::output::Counter,
    scan::{self, Escapes, NoRoom, Room, SliceSink},
};
#[cfg(feature = "alloc")]
use alloc::{string::String, vec::Vec};
use core::{
    convert::Infallible,
    fmt::{self, Write},
    str,
};

/// Where the output of an encoder goes.
pub(super) trait Sink {
    /// Why output was not taken.
    type Full;

    /// The bytes after the output so far where a kernel may write more of it, none for a sink that takes text alone;
    /// [`advance`](Sink::advance) then counts what was written there.
    fn room(&mut self) -> Room<'_> {
        Room::buffer(&mut [])
    }

    /// Counts the first `len` bytes of the room as output.
    ///
    /// # Safety
    ///
    /// They were written, and they are UTF-8.
    #[expect(unsafe_code, reason = "a kernel says how many bytes it wrote")]
    unsafe fn advance(&mut self, len: usize) {
        let _ = len;
    }

    /// Takes the output of `rest` by `escapes`, of which the first `run` bytes are known to stay as they are, in memory
    /// of its own, or gives `None` as a sink that has none.
    ///
    /// # Safety
    ///
    /// `rest` is UTF-8, or `escapes` escapes every non-ASCII byte, and its class passes the first `run` bytes.
    #[expect(unsafe_code, reason = "the output goes to strings without a check")]
    unsafe fn escaped(&mut self, rest: &[u8], run: usize, escapes: &Escapes) -> Option<Result<(), Self::Full>> {
        let _ = (rest, run, escapes);
        None
    }

    /// Appends a run of the input that stays as it is.
    fn text(&mut self, text: &str) -> Result<(), Self::Full>;

    /// [`text`](Sink::text) shorter than [`scan::SMALL`] bytes.
    #[inline]
    fn few(&mut self, text: &str) -> Result<(), Self::Full> {
        self.text(text)
    }

    /// Appends gathered output, whole characters: escapes, the `+` of spaces and copied runs.
    fn put(&mut self, bytes: &[u8]) -> Result<(), Self::Full>;

    /// Appends gathered output that is ASCII alone.
    ///
    /// # Safety
    ///
    /// Every byte is ASCII.
    #[expect(unsafe_code, reason = "text of ASCII bytes without the UTF-8 check that ASCII never fails")]
    unsafe fn put_ascii(&mut self, bytes: &[u8]) -> Result<(), Self::Full> {
        self.put(bytes)
    }
}

/// The octets of `text`, to which an escaping appends its output.
///
/// # Safety
///
/// What is appended to them is UTF-8, and nothing else changes.
#[cfg(feature = "alloc")]
#[inline]
#[expect(unsafe_code, reason = "output that is known to be UTF-8 goes to a string without a check")]
const unsafe fn octets_of(text: &mut String) -> &mut Vec<u8> {
    // SAFETY: the caller appends UTF-8 to a string, which stays UTF-8.
    unsafe { text.as_mut_vec() }
}

/// Appends `text`, shorter than [`scan::SMALL`] bytes, to `out` by a few words where there is room, since `push_str`
/// calls `memcpy` whatever the length. Out of line, as that call would be. The `memcpy` of common x86 systems takes
/// less time than this (measured), so there the string keeps to `push_str`.
#[cfg(feature = "alloc")]
#[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
#[inline(never)]
fn append(out: &mut String, text: &str) {
    match Sink::room(out).copy(0, text.as_bytes()) {
        #[expect(unsafe_code, reason = "bytes copied past the length of a string")]
        // SAFETY: this text, which is UTF-8, was copied to the start of the room.
        Some(len) => unsafe { Sink::advance(out, len) },
        None => out.push_str(text),
    }
}

#[cfg(feature = "alloc")]
impl Sink for String {
    type Full = Infallible;

    #[inline]
    fn room(&mut self) -> Room<'_> {
        #[expect(unsafe_code, reason = "a kernel writes to the spare capacity of a string")]
        // SAFETY: nothing is appended here. A `Room` writes past the length alone, and `advance` counts what is there.
        let octets = unsafe { octets_of(self) };
        Room::spare(octets)
    }

    #[inline]
    #[expect(unsafe_code, reason = "a kernel says how many bytes it wrote")]
    unsafe fn advance(&mut self, len: usize) {
        // SAFETY: the caller says that they are UTF-8.
        let octets = unsafe { octets_of(self) };
        debug_assert!(len <= octets.capacity() - octets.len(), "a room of fewer than {len} bytes was filled");
        // SAFETY: they lie in the room, which is the spare capacity, and were written there.
        unsafe {
            octets.set_len(octets.len() + len);
        }
    }

    #[expect(unsafe_code, reason = "a kernel writes to the spare capacity of a string")]
    unsafe fn escaped(&mut self, rest: &[u8], run: usize, escapes: &Escapes) -> Option<Result<(), Infallible>> {
        // SAFETY: the whole output of `rest` is appended. Escapes and `+` are ASCII, and what stays is ASCII alone, or
        // it is whole characters: the caller says that `rest` is then UTF-8, of which the class passes every non-ASCII
        // byte, so nothing comes between the bytes of a character. The backend tests and fuzz targets compare every
        // byte of every kernel's output with the scalar encoder's.
        let octets = unsafe { octets_of(self) };
        let before = octets.len();
        scan::encode_onto(rest, run, escapes, octets);
        // What was there before is not looked at again, so that many appends to one string take no longer each.
        debug_assert!(
            octets.get(before..).is_some_and(|output| str::from_utf8(output).is_ok()),
            "the output of an escaping is no text"
        );
        Some(Ok(()))
    }

    #[inline]
    fn text(&mut self, text: &str) -> Result<(), Infallible> {
        self.push_str(text);
        Ok(())
    }

    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    #[inline]
    fn few(&mut self, text: &str) -> Result<(), Infallible> {
        append(self, text);
        Ok(())
    }

    fn put(&mut self, bytes: &[u8]) -> Result<(), Infallible> {
        // Writing to a `String` never fails.
        let _ = put_text(self, bytes);
        Ok(())
    }

    #[expect(unsafe_code, reason = "text of ASCII bytes without the UTF-8 check that ASCII never fails")]
    unsafe fn put_ascii(&mut self, bytes: &[u8]) -> Result<(), Infallible> {
        // SAFETY: the caller says that they are ASCII.
        self.push_str(unsafe { ascii_str(bytes) });
        Ok(())
    }
}

impl Sink for SliceSink<'_> {
    type Full = NoRoom;

    #[inline]
    fn room(&mut self) -> Room<'_> {
        self.room()
    }

    #[inline]
    #[expect(unsafe_code, reason = "a kernel says how many bytes it wrote")]
    unsafe fn advance(&mut self, len: usize) {
        // SAFETY: the caller says that they were written.
        unsafe {
            self.advance(len);
        }
    }

    #[expect(unsafe_code, reason = "the escaping says how many bytes it wrote")]
    unsafe fn escaped(&mut self, rest: &[u8], run: usize, escapes: &Escapes) -> Option<Result<(), NoRoom>> {
        Some(match scan::encode_whole(rest, run, escapes, &mut self.room()) {
            Some(len) => {
                // SAFETY: the escaping wrote the first `len` bytes of the room.
                unsafe {
                    self.advance(len);
                }
                Ok(())
            }
            None => Err(NoRoom),
        })
    }

    #[inline]
    fn text(&mut self, text: &str) -> Result<(), NoRoom> {
        SliceSink::put(self, text.as_bytes())
    }

    // The slice takes bytes, so they are copied as they are; a debug build checks that they are whole characters, as
    // the sinks of text do.
    #[inline]
    fn put(&mut self, bytes: &[u8]) -> Result<(), NoRoom> {
        debug_assert!(str::from_utf8(bytes).is_ok(), "gathered output of whole characters holds {bytes:?}");
        SliceSink::put(self, bytes)
    }
}

impl Sink for fmt::Formatter<'_> {
    type Full = fmt::Error;

    fn text(&mut self, text: &str) -> fmt::Result {
        self.write_str(text)
    }

    fn put(&mut self, bytes: &[u8]) -> fmt::Result {
        put_text(self, bytes)
    }

    #[expect(unsafe_code, reason = "text of ASCII bytes without the UTF-8 check that ASCII never fails")]
    unsafe fn put_ascii(&mut self, bytes: &[u8]) -> fmt::Result {
        // SAFETY: the caller says that they are ASCII.
        self.write_str(unsafe { ascii_str(bytes) })
    }
}

/// Writes `bytes`, gathered output of whole characters and so UTF-8, as text. The check is ASCII's fast path for nearly
/// all of it.
#[inline]
fn put_text<W: Write>(out: &mut W, bytes: &[u8]) -> fmt::Result {
    match str::from_utf8(bytes) {
        Ok(text) => out.write_str(text),
        Err(_) => put_lossy(out, bytes),
    }
}

/// Writes `bytes`, which a kernel left with a cut character, as text with U+FFFD for each invalid sequence: the same in
/// every sink of text. It cannot happen, and a debug build stops here.
#[cold]
fn put_lossy<W: Write>(out: &mut W, bytes: &[u8]) -> fmt::Result {
    debug_assert!(str::from_utf8(bytes).is_ok(), "gathered output of whole characters holds {bytes:?}");
    for chunk in bytes.utf8_chunks() {
        out.write_str(chunk.valid())?;
        if !chunk.invalid().is_empty() {
            out.write_char(char::REPLACEMENT_CHARACTER)?;
        }
    }
    Ok(())
}

/// `bytes`, which are ASCII alone, as text, without the UTF-8 check, which is a tenth of the time of encoding a short
/// text.
///
/// # Safety
///
/// Every byte is ASCII.
#[expect(unsafe_code, reason = "text of ASCII bytes without the UTF-8 check that ASCII never fails")]
unsafe fn ascii_str(bytes: &[u8]) -> &str {
    debug_assert!(bytes.is_ascii(), "output of ASCII alone holds {bytes:?}");
    // SAFETY: every sequence of ASCII bytes is UTF-8.
    unsafe { str::from_utf8_unchecked(bytes) }
}

impl Sink for Counter {
    type Full = Infallible;

    fn text(&mut self, text: &str) -> Result<(), Infallible> {
        self.0 = self.0.saturating_add(text.len());
        Ok(())
    }

    fn put(&mut self, bytes: &[u8]) -> Result<(), Infallible> {
        self.0 = self.0.saturating_add(bytes.len());
        Ok(())
    }
}
