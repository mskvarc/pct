//! `application/x-www-form-urlencoded`, as the WHATWG URL Living Standard section 5 defines it: the body of an HTML
//! form submission and the query of most URLs.
//!
//! [`parse`] splits the input into name-value pairs whose [`Field`]s decode lazily, `+` and `%HH` in one pass, so `%2B`
//! stays `+`; [`Field::new`] makes a field of one name or value taken from elsewhere. A field gives the decoded octets,
//! the text the standard specifies (invalid UTF-8 replaced by U+FFFD), or strict UTF-8, and its raw bytes too.
//! [`Serializer`] appends pairs to a `String`.
//!
//! With the `serde` feature, [`from_str`] and [`from_bytes`] read a form into a typed value, [`Deserializer`] reads any
//! sequence of pairs, and a [`Field`] is the serde deserializer of its own name or value, so typed reading sees the
//! pairs and the text that [`parse`] gives. A member that is a list takes the value of every pair that has its name.
//! The [`Serializer`] is not serde's: it writes pairs, not structs.
//!
//! ```
//! use pct::form;
//!
//! let pairs: Vec<_> = form::parse(b"q=rust+simd&lang=%C3%A9&flag")
//!     .map(|(name, value)| (name.decode_utf8_lossy(), value.decode_utf8_lossy()))
//!     .collect();
//! assert_eq!(
//!     pairs,
//!     [
//!         ("q".into(), "rust simd".into()),
//!         ("lang".into(), "é".into()),
//!         ("flag".into(), "".into())
//!     ]
//! );
//!
//! let mut body = String::new();
//! form::Serializer::new(&mut body)
//!     .append_pair("q", "rust & simd")
//!     .append_pair("n", "1+1");
//! assert_eq!(body, "q=rust+%26+simd&n=1%2B1");
//! ```

#[cfg(feature = "serde")]
mod serde;
mod serializer;

#[cfg(feature = "serde")]
pub use crate::form::serde::{DeserializeError, Deserializer, from_bytes, from_str};
pub use crate::form::serializer::Serializer;
use crate::{
    Encoded,
    scan::{self, mode::Form},
    utf8,
    whatwg,
};
use alloc::borrow::Cow;
use core::{fmt, iter::FusedIterator, str::Utf8Error};

/// Splits `input` into its name-value pairs.
///
/// Empty sequences between `&`s are skipped, a sequence without `=` is a name with an empty value, and the value of a
/// sequence runs from its first `=` to its end.
///
/// ```
/// let names: Vec<_> = pct::form::parse(b"&a=1=2&&b")
///     .map(|(name, value)| (name.raw(), value.raw()))
///     .collect();
/// assert_eq!(names, [(&b"a"[..], &b"1=2"[..]), (b"b", b"")]);
/// ```
#[must_use]
pub fn parse<T: AsRef<[u8]> + ?Sized>(input: &T) -> Pairs<'_> {
    Pairs { rest: input.as_ref() }
}

/// Encodes `text` for a form: [`whatwg::FORM`], which writes a space as `+`.
///
/// ```
/// assert_eq!(pct::form::encode("a b+c").to_string(), "a+b%2Bc");
/// ```
#[must_use]
pub const fn encode(text: &str) -> Encoded<'_> {
    whatwg::FORM.encode(text)
}

/// The name-value pairs of a form, from [`parse`].
#[derive(Clone)]
pub struct Pairs<'a> {
    /// The input after the pairs already yielded.
    rest: &'a [u8],
}

// Shows the bytes as escaped text; a derive would show numbers.
impl fmt::Debug for Pairs<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pairs")
            .field("rest", &format_args!("\"{}\"", self.rest.escape_ascii()))
            .finish()
    }
}

impl<'a> Iterator for Pairs<'a> {
    type Item = (Field<'a>, Field<'a>);

    fn next(&mut self) -> Option<(Field<'a>, Field<'a>)> {
        while !self.rest.is_empty() {
            let (sequence, rest) = match scan::find_byte(self.rest, b'&') {
                Some(at) => (self.rest.get(..at).unwrap_or_default(), self.rest.get(at + 1..).unwrap_or_default()),
                None => (self.rest, &[][..]),
            };
            self.rest = rest;
            if sequence.is_empty() {
                continue;
            }
            return Some(match scan::find_byte(sequence, b'=') {
                Some(at) => (Field(sequence.get(..at).unwrap_or_default()), Field(sequence.get(at + 1..).unwrap_or_default())),
                None => (Field(sequence), Field(&[])),
            });
        }
        None
    }
}

impl FusedIterator for Pairs<'_> {}

/// A name or a value of a form, decoded on request.
///
/// Decoding turns each `+` into a space and each `%HH` into its octet in one pass, and keeps a `%` that starts no
/// escape.
#[derive(Clone, Copy)]
pub struct Field<'a>(&'a [u8]);

// Shows the bytes as escaped text; a derive would show numbers.
impl fmt::Debug for Field<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Field(\"{}\")", self.0.escape_ascii())
    }
}

impl<'a> Field<'a> {
    /// One name or value of a form taken from elsewhere, to decode: `+` becomes a space and `%HH` its octet. Nothing is
    /// decoded until a method asks.
    ///
    /// ```
    /// assert_eq!(
    ///     pct::form::Field::new("50%25+off").decode_utf8_lossy(),
    ///     "50% off"
    /// );
    /// ```
    #[must_use]
    pub fn new<T: AsRef<[u8]> + ?Sized>(field: &'a T) -> Field<'a> {
        Field(field.as_ref())
    }

    /// The bytes as they appear in the input.
    #[must_use]
    pub const fn raw(&self) -> &'a [u8] {
        self.0
    }

    /// The decoded octets, borrowed when nothing needed decoding.
    ///
    /// ```
    /// let (_, value) = pct::form::parse(b"v=a+b%2B%zz").next().ok_or("no pair")?;
    /// assert_eq!(&*value.decode(), b"a b+%zz");
    /// # Ok::<(), &str>(())
    /// ```
    #[must_use]
    #[inline]
    pub fn decode(&self) -> Cow<'a, [u8]> {
        scan::decode::<Form>(self.0)
    }

    /// The decoded text as the standard specifies it: each invalid UTF-8 sequence replaced by U+FFFD.
    ///
    /// ```
    /// assert_eq!(
    ///     pct::form::Field::new("%FF+x").decode_utf8_lossy(),
    ///     "\u{FFFD} x"
    /// );
    /// ```
    #[must_use]
    pub fn decode_utf8_lossy(&self) -> Cow<'a, str> {
        utf8::cow_str_lossy(self.decode())
    }

    /// The decoded octets as UTF-8 text, checked strictly.
    ///
    /// ```
    /// assert_eq!(pct::form::Field::new("a+%C3%A9").decode_utf8()?, "a é");
    /// assert!(pct::form::Field::new("%FF").decode_utf8().is_err());
    /// # Ok::<(), core::str::Utf8Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The `Utf8Error` of the decoded octets.
    pub fn decode_utf8(&self) -> Result<Cow<'a, str>, Utf8Error> {
        utf8::cow_str(self.decode())
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        form::{Field, parse},
        oracle,
    };
    use std::{borrow::Cow, format, string::String, vec::Vec};

    /// The pairs of `input`, decoded as the standard specifies.
    fn pairs(input: &[u8]) -> Vec<(String, String)> {
        parse(input)
            .map(|(name, value)| (name.decode_utf8_lossy().into_owned(), value.decode_utf8_lossy().into_owned()))
            .collect()
    }

    #[test]
    fn sequences_split_at_ampersands_and_the_first_equals_sign() {
        assert_eq!(pairs(b""), []);
        assert_eq!(pairs(b"&&"), []);
        assert_eq!(pairs(b"a"), [("a".into(), String::new())]);
        assert_eq!(pairs(b"=b"), [(String::new(), "b".into())]);
        assert_eq!(pairs(b"a==b&c="), [("a".into(), "=b".into()), ("c".into(), String::new())]);
    }

    #[test]
    fn plus_and_escapes_decode_in_one_pass() {
        assert_eq!(pairs(b"a+b=%2B%20+"), [("a b".into(), "+  ".into())]);
        assert_eq!(pairs(b"%=%4%zz%"), [("%".into(), "%4%zz%".into())]);
        assert_eq!(pairs(b"%FF=%C3%A9"), [("\u{FFFD}".into(), "é".into())]);
    }

    #[test]
    fn long_fields_decode_across_windows() {
        for len in [64, 100, 255, 256, 257, 258, 511, 600] {
            for at in [0, 61, 253, 254, 255, 256, 509] {
                for plus in [0, 1, 7] {
                    let mut field: Vec<u8> = (0..len).map(|i| if plus > 0 && i % plus == 0 { b'+' } else { b'a' }).collect();
                    if let Some(slot) = field.get_mut(at..at + 3) {
                        slot.copy_from_slice(b"%2B");
                    }
                    let spaced: Vec<u8> = field.iter().map(|&byte| if byte == b'+' { b' ' } else { byte }).collect();
                    assert_eq!(Field(&field).decode(), oracle::decode_lenient(&spaced), "{len} {at} {plus}");
                }
            }
        }
    }

    #[test]
    fn fields_borrow_when_nothing_decodes() {
        assert!(matches!(Field(b"plain%zz").decode(), Cow::Borrowed(b"plain%zz")));
        assert!(matches!(Field(b"a+b").decode(), Cow::Owned(_)));
        assert!(Field(b"%FF").decode_utf8().is_err());
        assert_eq!(format!("{:?}", Field(b"a\xFF")), r#"Field("a\xff")"#);
    }
}
