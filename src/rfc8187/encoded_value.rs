//! An extended value to write.

use crate::{
    BufferTooSmall,
    encoder::{Composite, Output},
    rfc8187::{Language, VALUE},
};
use core::fmt::{self, Display};

/// An extended value in UTF-8, from [`encode`](crate::rfc8187::encode), written with [`Display`] as
/// `UTF-8'language'value`.
///
/// ```
/// let value = pct::rfc8187::encode("€ rates", None);
/// assert_eq!(value.to_string(), "UTF-8''%E2%82%AC%20rates");
/// assert_eq!(value.encoded_len(), 24);
/// ```
#[derive(Clone, Copy, Debug)]
pub struct EncodedValue<'a> {
    /// The text to encode.
    value: &'a str,
    /// The language of the text.
    language: Option<Language<'a>>,
}

impl<'a> EncodedValue<'a> {
    /// The encoding of `value` with the language `language`.
    pub(crate) const fn new(value: &'a str, language: Option<Language<'a>>) -> EncodedValue<'a> {
        EncodedValue { value, language }
    }

    /// The exact length of the output in bytes, or `usize::MAX` when it would not fit a `usize`.
    ///
    /// ```
    /// let value = pct::rfc8187::encode("€ rates", None);
    /// assert_eq!(value.encoded_len(), value.to_string().len());
    /// ```
    #[must_use]
    pub fn encoded_len(&self) -> usize {
        self.output_len()
    }

    /// Writes the output into `out` and returns its length.
    /// Bytes of `out` past that length may be overwritten as well, since the escaping kernels write whole chunks.
    ///
    /// ```
    /// let mut out = [0u8; 16];
    /// let len = pct::rfc8187::encode("a b", None).encode_to_slice(&mut out)?;
    /// assert_eq!(&out[..len], b"UTF-8''a%20b");
    /// # Ok::<(), pct::BufferTooSmall>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`BufferTooSmall`] with the length needed when `out` is too short; what `out` then holds is unspecified.
    pub fn encode_to_slice(&self, out: &mut [u8]) -> Result<usize, BufferTooSmall> {
        self.output_to_slice(out)
    }
}

impl Composite for EncodedValue<'_> {
    fn write_to<O: Output>(&self, out: &mut O) -> fmt::Result {
        out.write_str("UTF-8'")?;
        if let Some(language) = self.language {
            out.write_str(language.as_str())?;
        }
        out.write_str("'")?;
        out.encoded(&VALUE.encode(self.value))
    }
}

impl Display for EncodedValue<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write_to(f)
    }
}
