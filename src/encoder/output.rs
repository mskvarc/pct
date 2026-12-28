//! Where the output of a type that wraps encoded text in fixed text goes: a formatter, a string, a count or a caller's
//! slice. Such a type writes its output once, to any [`Output`], and gets `Display`, its length and its slice form
//! from that one function.

use crate::{
    BufferTooSmall,
    Encoded,
    scan::{NoRoom, SliceSink},
};
#[cfg(feature = "alloc")]
use alloc::string::String;
use core::fmt::{self, Write};

/// A destination for fixed text and the output of an [`Encoded`].
pub(crate) trait Output: Write {
    /// Appends the rest of the output of `encoded`.
    fn encoded(&mut self, encoded: &Encoded<'_>) -> fmt::Result;
}

impl Output for fmt::Formatter<'_> {
    fn encoded(&mut self, encoded: &Encoded<'_>) -> fmt::Result {
        fmt::Display::fmt(encoded, self)
    }
}

#[cfg(feature = "alloc")]
impl Output for String {
    fn encoded(&mut self, encoded: &Encoded<'_>) -> fmt::Result {
        encoded.encode_into(self);
        Ok(())
    }
}

/// A destination that only counts the bytes of the output, saturating at `usize::MAX`: the length of an encoder's
/// output, and of a composite's.
pub(crate) struct Counter(pub(crate) usize);

impl Write for Counter {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.0 = self.0.saturating_add(text.len());
        Ok(())
    }
}

impl Output for Counter {
    fn encoded(&mut self, encoded: &Encoded<'_>) -> fmt::Result {
        self.0 = self.0.saturating_add(encoded.encoded_len());
        Ok(())
    }
}

/// A caller's slice refuses the first part that does not fit.
impl Write for SliceSink<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.put(text.as_bytes()).map_err(|NoRoom| fmt::Error)
    }
}

impl Output for SliceSink<'_> {
    fn encoded(&mut self, encoded: &Encoded<'_>) -> fmt::Result {
        let len = encoded.write_to_slice(self.room()).ok_or(fmt::Error)?;
        #[expect(unsafe_code, reason = "the encoder says how many bytes it wrote")]
        // SAFETY: the encoder wrote the first `len` bytes of the room.
        unsafe {
            self.advance(len);
        }
        Ok(())
    }
}

/// A type whose output is fixed text around the output of encoders, written once by [`write_to`](Composite::write_to)
/// for every [`Output`].
pub(crate) trait Composite {
    /// Writes the whole output to `out`.
    fn write_to<O: Output>(&self, out: &mut O) -> fmt::Result;

    /// The exact length of the output in bytes, or `usize::MAX` when it would not fit a `usize`.
    fn output_len(&self) -> usize {
        let mut counter = Counter(0);
        // A count takes everything.
        let _ = self.write_to(&mut counter);
        counter.0
    }

    /// Writes the output into `out` and returns its length, or the length `out` lacks room for.
    fn output_to_slice(&self, out: &mut [u8]) -> Result<usize, BufferTooSmall> {
        let mut slice = SliceSink::new(out);
        match self.write_to(&mut slice) {
            Ok(()) => Ok(slice.len()),
            Err(fmt::Error) => Err(BufferTooSmall::new(self.output_len())),
        }
    }
}
