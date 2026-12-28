//! Lenient percent-decoding of strings that were never validated: the WHATWG URL percent-decode algorithm, in which a
//! `%` that starts no escape stays as it is.
//!
//! Strict decoding is [`decode`](crate::decode), which gives what validation followed by decoding,
//! `Pct::new(text)?.decode()`, gives, so there is one strict definition.

use crate::hex;
#[cfg(feature = "alloc")]
use crate::{
    scan::{self, mode::Lenient},
    utf8,
};
#[cfg(feature = "alloc")]
use alloc::{borrow::Cow, vec::Vec};
use core::iter::FusedIterator;
#[cfg(feature = "alloc")]
use core::str::Utf8Error;

/// Decodes `input` leniently: each `%HH` becomes its octet, and a `%` that starts no escape stays as it is.
///
/// ```
/// let decoded = pct::decode_lenient("a%20b%zz%".as_bytes());
/// assert_eq!(decoded.into_utf8()?, "a b%zz%");
/// # Ok::<(), core::str::Utf8Error>(())
/// ```
#[must_use]
pub fn decode_lenient<T: AsRef<[u8]> + ?Sized>(input: &T) -> DecodeLenient<'_> {
    DecodeLenient { rest: input.as_ref() }
}

/// The lenient decoding of an input, from [`decode_lenient`]: an iterator of octets with conversions to the whole
/// result.
#[derive(Clone, Debug)]
pub struct DecodeLenient<'a> {
    /// What is left to decode.
    rest: &'a [u8],
}

#[cfg(feature = "alloc")]
impl<'a> DecodeLenient<'a> {
    /// The decoded octets, borrowed when no escape needed decoding.
    ///
    /// ```
    /// assert_eq!(&*pct::decode_lenient("%FF%zz").into_bytes(), b"\xFF%zz");
    /// ```
    #[must_use]
    #[inline]
    pub fn into_bytes(self) -> Cow<'a, [u8]> {
        scan::decode::<Lenient>(self.rest)
    }

    /// The decoded octets as UTF-8 text, checked strictly.
    ///
    /// ```
    /// assert_eq!(pct::decode_lenient("caf%C3%A9").into_utf8()?, "café");
    /// # Ok::<(), core::str::Utf8Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The `Utf8Error` of the decoded octets.
    #[inline]
    pub fn into_utf8(self) -> Result<Cow<'a, str>, Utf8Error> {
        utf8::cow_str(self.into_bytes())
    }

    /// The decoded octets as text, each invalid UTF-8 sequence replaced by U+FFFD.
    ///
    /// ```
    /// assert_eq!(pct::decode_lenient("%FF").into_utf8_lossy(), "\u{FFFD}");
    /// ```
    #[must_use]
    #[inline]
    pub fn into_utf8_lossy(self) -> Cow<'a, str> {
        utf8::cow_str_lossy(self.into_bytes())
    }

    /// Appends the decoded octets to `out`, copying the runs between escapes whole.
    ///
    /// ```
    /// let mut out = b"prefix:".to_vec();
    /// pct::decode_lenient("a%20b").decode_into(&mut out);
    /// assert_eq!(out, b"prefix:a b");
    /// ```
    pub fn decode_into(self, out: &mut Vec<u8>) {
        // One pass: the kernels check the two bytes after each `%` as they read them, and keep a `%` that starts no
        // escape.
        scan::decode_onto::<Lenient>(self.rest, out);
    }
}

impl Iterator for DecodeLenient<'_> {
    type Item = u8;

    fn next(&mut self) -> Option<u8> {
        let (octet, rest) = match self.rest {
            [b'%', hi, lo, rest @ ..] if hex::is_digit(*hi) && hex::is_digit(*lo) => (hex::decode_valid(*hi, *lo), rest),
            [byte, rest @ ..] => (*byte, rest),
            [] => return None,
        };
        self.rest = rest;
        Some(octet)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.rest.len().div_ceil(3), Some(self.rest.len()))
    }
}

impl FusedIterator for DecodeLenient<'_> {}

#[cfg(test)]
#[cfg(feature = "alloc")]
mod tests {
    use crate::decode_lenient;
    use std::borrow::Cow;

    #[test]
    fn a_percent_that_starts_no_escape_stays() {
        for (input, expected) in [("%", "%"), ("%4", "%4"), ("%%41", "%A"), ("%g1", "%g1"), ("100%", "100%"), ("%%34%31", "%41")] {
            assert_eq!(decode_lenient(input).into_utf8().unwrap(), expected, "{input:?}");
            assert_eq!(decode_lenient(input).collect::<Vec<u8>>(), expected.as_bytes(), "{input:?}");
        }
    }

    #[test]
    fn undecodable_input_is_borrowed() {
        assert!(matches!(decode_lenient("a%zz").into_bytes(), Cow::Borrowed(b"a%zz")));
        assert!(matches!(decode_lenient("a%41").into_bytes(), Cow::Owned(_)));
    }

    #[test]
    fn octets_that_are_not_utf8_are_kept_or_replaced() {
        assert_eq!(&*decode_lenient("%FF").into_bytes(), b"\xFF");
        assert!(decode_lenient("%FF").into_utf8().is_err());
        assert_eq!(decode_lenient("a%FFb").into_utf8_lossy(), "a\u{FFFD}b");
        assert_eq!(decode_lenient(b"\xFF").into_utf8_lossy(), "\u{FFFD}");
    }
}
