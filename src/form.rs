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
#[cfg(feature = "serde")]
use crate::hex;
use crate::{
    Encoded,
    scan::{self, Splitter, mode::Form, split::Known},
    utf8,
    whatwg,
};
use alloc::borrow::Cow;
#[cfg(feature = "serde")]
use core::iter;
use core::{
    fmt,
    iter::FusedIterator,
    str::{self, Utf8Error},
};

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
    Pairs {
        rest: input.as_ref(),
        splitter: Splitter::new(),
    }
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
    /// What the scanner knows of the start of `rest`.
    splitter: Splitter,
}

// Shows the bytes as escaped text; a derive would show numbers, and what the scanner keeps says nothing of the form.
impl fmt::Debug for Pairs<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pairs")
            .field("rest", &format_args!("\"{}\"", self.rest.escape_ascii()))
            .finish()
    }
}

impl<'a> Iterator for Pairs<'a> {
    type Item = (Field<'a>, Field<'a>);

    #[inline]
    fn next(&mut self) -> Option<(Field<'a>, Field<'a>)> {
        while !self.rest.is_empty() {
            let found = scan::take_sequence(&mut self.splitter, self.rest);
            let sequence = self.rest.get(..found.end).unwrap_or(self.rest);
            self.rest = self.rest.get(found.end + 1..).unwrap_or_default();
            if sequence.is_empty() {
                continue;
            }
            let name = Field {
                bytes: sequence.get(..found.name).unwrap_or(sequence),
                known: found.name_is,
            };
            let value = Field {
                bytes: sequence.get(found.name + 1..).unwrap_or_default(),
                known: found.value_is,
            };
            return Some((name, value));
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
pub struct Field<'a> {
    /// The bytes as they appear in the input.
    bytes: &'a [u8],
    /// What the decoding may take for granted: that the bytes are their own decoded octets, or their own decoded text
    /// too. [`parse`] learns it while it splits the form. Of a field made by [`Field::new`] nothing is known, so the
    /// decoding searches its bytes and checks its text.
    known: Known,
}

// Shows the bytes as escaped text; a derive would show numbers.
impl fmt::Debug for Field<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Field(\"{}\")", self.bytes.escape_ascii())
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
        Field {
            bytes: field.as_ref(),
            known: Known::Nothing,
        }
    }

    /// The bytes as they appear in the input.
    #[must_use]
    pub const fn raw(&self) -> &'a [u8] {
        self.bytes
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
        match self.known {
            Known::Nothing => scan::decode::<Form>(self.bytes),
            Known::Octets | Known::Text => Cow::Borrowed(self.bytes),
        }
    }

    /// The decoded octets one by one, with no buffer for them.
    #[cfg(feature = "serde")]
    fn octets(&self) -> impl Iterator<Item = u8> {
        let mut at = 0;
        iter::from_fn(move || {
            let byte = *self.bytes.get(at)?;
            let (octet, len) = match byte {
                b'+' => (b' ', 1),
                b'%' => hex::escape_at(self.bytes, at).map_or((b'%', 1), |octet| (octet, 3)),
                _ => (byte, 1),
            };
            at += len;
            Some(octet)
        })
    }

    /// Whether the decoded octets are `octets`, told without a buffer for them: a field with nothing to decode is
    /// compared as it is, and any other is decoded up to the first difference, which between two names is mostly their
    /// first byte.
    #[cfg(feature = "serde")]
    fn decodes_to(&self, octets: &[u8]) -> bool {
        match self.known {
            Known::Nothing => self.octets().eq(octets.iter().copied()),
            Known::Octets | Known::Text => self.bytes == octets,
        }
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
    #[inline]
    pub fn decode_utf8_lossy(&self) -> Cow<'a, str> {
        match self.written_text() {
            Some(text) => Cow::Borrowed(text),
            None => self.decode_checked_lossy(),
        }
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
    #[inline]
    pub fn decode_utf8(&self) -> Result<Cow<'a, str>, Utf8Error> {
        match self.written_text() {
            Some(text) => Ok(Cow::Borrowed(text)),
            None => self.decode_checked(),
        }
    }

    /// [`decode_utf8_lossy`](Field::decode_utf8_lossy) of a field that is not known to be its own text. Out of line, so
    /// that the answer for most fields, the text as it is written, is small enough to be inlined.
    #[inline(never)]
    fn decode_checked_lossy(&self) -> Cow<'a, str> {
        utf8::cow_str_lossy(self.decode())
    }

    /// [`decode_utf8`](Field::decode_utf8) of a field that is not known to be its own text, out of line for the same
    /// reason.
    #[inline(never)]
    fn decode_checked(&self) -> Result<Cow<'a, str>, Utf8Error> {
        utf8::cow_str(self.decode())
    }

    /// The bytes as text, where they are known to be their own decoded text: what both decodings to text give then,
    /// with no search for an escape and no check of UTF-8.
    #[inline]
    fn written_text(&self) -> Option<&'a str> {
        if self.known != Known::Text {
            return None;
        }
        debug_assert!(self.bytes.is_ascii(), "a field that is not ASCII counts as text: {self:?}");
        #[expect(unsafe_code, reason = "text of ASCII bytes without the UTF-8 check that ASCII never fails")]
        // SAFETY: the iterator of `parse` alone makes a field that is known to be text, of bytes of which its scan found
        // every one below 0x80, and every sequence of bytes below 0x80 is UTF-8. The field gives those same bytes: it
        // has no method that changes them or what is known of them.
        let text = unsafe { str::from_utf8_unchecked(self.bytes) };
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        form::{Field, parse},
        oracle,
        scan::split::Known,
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
                    assert_eq!(Field::new(&field).decode(), oracle::decode_lenient(&spaced), "{len} {at} {plus}");
                }
            }
        }
    }

    /// Whether decoding changes `field`: whether it holds a `+` or a `%`, which is all that the form's scan looks for.
    fn escaped(field: &Field<'_>) -> bool {
        field.raw().iter().any(|byte| matches!(byte, b'%' | b'+'))
    }

    #[test]
    fn a_parsed_field_knows_when_nothing_decodes() {
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut below = move |bound: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            usize::try_from(state % 1024).unwrap() % bound
        };
        let (mut plain, mut text, mut long) = (0, 0, 0);
        let forms = if cfg!(miri) { 20 } else { 5_000 };
        for _ in 0..forms {
            let mut form = Vec::new();
            for _ in 0..below(30) {
                // Mostly letters, so that fields run to some length, and now and then a long one.
                let len = if below(16) == 0 { below(150) } else { below(24) };
                form.extend((0..len).map(|_| if below(5) == 0 { b"&=%+2\xC3\x80\xFF"[below(8)] } else { b'a' }));
                form.push(b'&');
            }
            for (name, value) in parse(&form) {
                // Nothing is known of a field that does not hold of it, and all that holds is known of every field
                // that the scan saw whole: a name of at most 64 bytes and the value of a sequence of at most 64.
                let whole = [name.raw().len() <= 64, name.raw().len() + 1 + value.raw().len() <= 64];
                for (field, whole) in [name, value].into_iter().zip(whole) {
                    let holds = match (escaped(&field), field.raw().is_ascii()) {
                        (true, _) => Known::Nothing,
                        (false, false) => Known::Octets,
                        (false, true) => Known::Text,
                    };
                    assert!(field.known <= holds, "{field:?}");
                    if whole {
                        assert_eq!(field.known, holds, "{field:?}");
                    } else {
                        long += 1;
                    }
                    // What the field knows changes nothing of what it decodes to.
                    let unknown = Field::new(field.raw());
                    assert_eq!(field.decode(), unknown.decode(), "{field:?}");
                    assert_eq!(field.decode_utf8_lossy(), unknown.decode_utf8_lossy(), "{field:?}");
                    assert_eq!(field.decode_utf8().ok(), unknown.decode_utf8().ok(), "{field:?}");
                    if field.known >= Known::Octets {
                        assert!(matches!(field.decode(), Cow::Borrowed(_)), "{field:?}");
                        plain += 1;
                    }
                    if field.known == Known::Text {
                        assert!(matches!(field.decode_utf8_lossy(), Cow::Borrowed(_)), "{field:?}");
                        assert!(matches!(field.decode_utf8(), Ok(Cow::Borrowed(_))), "{field:?}");
                        text += 1;
                    }
                }
            }
        }
        assert!(plain > text && text > forms / 50 && long > forms / 500, "{plain} {text} {long}");
        assert_eq!(Field::new("plain").known, Known::Nothing);
    }

    #[cfg(feature = "serde")]
    #[test]
    fn a_field_is_compared_with_octets_as_its_decoding_is() {
        let fields: [&[u8]; 28] = [
            b"",
            b"a",
            b"ab",
            b"a+b",
            b"a b",
            b"a%20b",
            b"a%2Bb",
            b"a%2bb",
            b"%61",
            b"%6",
            b"%",
            b"%zz",
            b"%25",
            b"%2",
            b"%41%",
            b"%4%31",
            b"\xFF",
            b"%FF",
            b"%ff",
            b"\xC3\xA9",
            b"%C3%A9",
            b"+",
            b" ",
            b"%20",
            b"%2B",
            b"%2",
            b"a%",
            b"%61b",
        ];
        for written in fields {
            // The field as it is given, and as the parser gives it, which knows what it holds.
            let parsed = parse(written).next().map(|(name, _)| name);
            for field in [Some(Field::new(written)), parsed.filter(|name| name.raw() == written)].into_iter().flatten() {
                // Under Miri, against every fifth of them.
                for other in fields.into_iter().step_by(if cfg!(miri) { 5 } else { 1 }) {
                    for octets in [other, &*Field::new(other).decode()] {
                        assert_eq!(field.decodes_to(octets), *field.decode() == *octets, "{field:?} {:?}", octets.escape_ascii());
                    }
                }
            }
        }
    }

    #[test]
    fn fields_borrow_when_nothing_decodes() {
        assert!(matches!(Field::new(b"plain%zz").decode(), Cow::Borrowed(b"plain%zz")));
        assert!(matches!(Field::new(b"a+b").decode(), Cow::Owned(_)));
        assert!(Field::new(b"%FF").decode_utf8().is_err());
        assert_eq!(format!("{:?}", Field::new(b"a\xFF")), r#"Field("a\xff")"#);
    }
}
