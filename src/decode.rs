//! Strict percent-decoding of text that was never validated, in one pass.

use crate::{
    Error,
    scan::{self, mode::Checked},
};
use alloc::borrow::Cow;

/// Decodes `input` strictly: each `%HH` becomes its octet, and a `%` that starts no escape is an error.
///
/// For text, the result and the error are those of [`Pct::new`](crate::Pct::new) followed by
/// [`Pct::decode`](crate::Pct::decode), computed in one pass: the decoder checks the two bytes after each `%` as it
/// reads them. Bytes need not be UTF-8, which [`Pct::from_bytes`](crate::Pct::from_bytes) requires, since only the
/// escapes are checked. Keep [`Pct`](crate::Pct) for text that is used again, compared or split, since it is checked
/// once; [`decode_lenient`](crate::decode_lenient) keeps a `%` that starts no escape instead.
///
/// ```
/// use std::borrow::Cow;
///
/// assert_eq!(&*pct::decode("caf%C3%A9")?, "café".as_bytes());
/// assert!(matches!(pct::decode("plain")?, Cow::Borrowed(b"plain")));
/// assert_eq!(pct::decode("100%").unwrap_err().index(), 3);
/// assert_eq!(&*pct::decode(b"\xFF%41")?, b"\xFFA");
/// assert!(pct::Pct::from_bytes(b"\xFF%41").is_err());
/// # Ok::<(), pct::Error>(())
/// ```
///
/// # Errors
///
/// [`ErrorKind::InvalidEscape`](crate::ErrorKind::InvalidEscape) at the first `%` that is not followed by two hex
/// digits.
#[inline]
pub fn decode<T: AsRef<[u8]> + ?Sized>(input: &T) -> Result<Cow<'_, [u8]>, Error> {
    scan::decode::<Checked>(input.as_ref())
}
