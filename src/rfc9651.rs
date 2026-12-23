//! Display Strings of HTTP Structured Fields, RFC 9651 section 3.3.8: Unicode text written as `%"…"`, with every byte
//! outside printable ASCII, and `%` and `"`, escaped in lowercase hex.
//!
//! ```
//! use pct::rfc9651;
//!
//! let text = rfc9651::serialize_display_string("füü \"q\"").to_string();
//! assert_eq!(text, r#"%"f%c3%bc%c3%bc %22q%22""#);
//! assert_eq!(
//!     rfc9651::parse_display_string(&text)?,
//!     ("füü \"q\"".into(), "")
//! );
//! # Ok::<(), rfc9651::ParseError>(())
//! ```
//!
//! Parsing follows section 4.2.10 exactly: uppercase hex, bytes outside space and VCHAR, a missing closing `"` and
//! octets that are not UTF-8 are errors.

#[cfg(feature = "alloc")]
use crate::scan;
use crate::{
    BufferTooSmall,
    Encoder,
    HexCase,
    Set,
    encoder::{Composite, Output},
};
#[cfg(feature = "alloc")]
use alloc::{borrow::Cow, string::String, vec::Vec};
use core::{
    error,
    fmt::{self, Display},
};

/// The encoder of a Display String's content: space and VCHAR stay, except `%` and `"`; everything else is escaped in
/// lowercase hex.
pub const DISPLAY_STRING: Encoder = Set::EMPTY.add_range(0x20, 0x7E).remove(b'"').encoder().with_hex_case(HexCase::Lower);

/// Serializes `text` as a Display String, `%"` and the encoded text and `"`, when written with [`Display`].
///
/// ```
/// assert_eq!(
///     pct::rfc9651::serialize_display_string("100% ✓").to_string(),
///     r#"%"100%25 %e2%9c%93""#
/// );
/// ```
#[must_use]
pub const fn serialize_display_string(text: &str) -> SerializedDisplayString<'_> {
    SerializedDisplayString { text }
}

/// A Display String to write, from [`serialize_display_string`].
#[derive(Clone, Copy, Debug)]
pub struct SerializedDisplayString<'a> {
    /// The text the Display String holds.
    text: &'a str,
}

impl SerializedDisplayString<'_> {
    /// The exact length of the Display String in bytes, `%"` and `"` included, or `usize::MAX` when it would not fit a
    /// `usize`.
    ///
    /// ```
    /// assert_eq!(
    ///     pct::rfc9651::serialize_display_string("✓").encoded_len(),
    ///     r#"%"%e2%9c%93""#.len()
    /// );
    /// ```
    #[must_use]
    pub fn encoded_len(&self) -> usize {
        self.output_len()
    }

    /// Writes the Display String into `out` and returns its length.
    /// Bytes of `out` past that length may be overwritten as well, since the escaping kernels write whole chunks.
    ///
    /// ```
    /// let mut out = [0u8; 16];
    /// let len = pct::rfc9651::serialize_display_string("a\"b").encode_to_slice(&mut out)?;
    /// assert_eq!(&out[..len], br#"%"a%22b""#);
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

impl Composite for SerializedDisplayString<'_> {
    fn write_to<O: Output>(&self, out: &mut O) -> fmt::Result {
        out.write_str("%\"")?;
        out.encoded(&DISPLAY_STRING.encode(self.text))?;
        out.write_str("\"")
    }
}

impl Display for SerializedDisplayString<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write_to(f)
    }
}

/// Parses the Display String at the start of `input`, and returns its text with the input after it, so that a
/// Structured Field parser can go on.
///
/// The text is borrowed when the Display String holds no escape.
///
/// ```
/// use pct::rfc9651::{ParseErrorKind, parse_display_string};
///
/// assert_eq!(
///     parse_display_string(r#"%"caf%c3%a9", 1"#)?,
///     ("café".into(), ", 1")
/// );
/// assert_eq!(
///     parse_display_string(r#"%"%C3%A9""#).map_err(|error| error.kind()),
///     Err(ParseErrorKind::InvalidEscape)
/// );
/// # Ok::<(), pct::rfc9651::ParseError>(())
/// ```
///
/// # Errors
///
/// [`ParseError`] with the byte offset of the first defect.
#[cfg(feature = "alloc")]
pub fn parse_display_string(input: &str) -> Result<(Cow<'_, str>, &str), ParseError> {
    let bytes = input.as_bytes();
    if !bytes.starts_with(b"%\"") {
        return Err(ParseError::new(ParseErrorKind::NotDisplayString, 0));
    }
    let class = DISPLAY_STRING.scan();
    let mut decoded: Option<Vec<u8>> = None;
    let mut run = 2;
    let mut at = 2;
    loop {
        at += scan::find_stop(bytes.get(at..).unwrap_or_default(), &class);
        match bytes.get(at) {
            None => return Err(ParseError::new(ParseErrorKind::Unterminated, at)),
            Some(b'"') => {
                let rest = input.get(at + 1..).unwrap_or_default();
                let Some(mut octets) = decoded else {
                    return Ok((Cow::Borrowed(input.get(run..at).unwrap_or_default()), rest));
                };
                octets.extend_from_slice(bytes.get(run..at).unwrap_or_default());
                return match String::from_utf8(octets) {
                    Ok(text) => Ok((Cow::Owned(text), rest)),
                    Err(error) => Err(ParseError::new(
                        ParseErrorKind::InvalidUtf8,
                        input_offset(bytes, error.utf8_error().valid_up_to()),
                    )),
                };
            }
            Some(b'%') => {
                let octet = lowercase_escape(bytes, at).ok_or(ParseError::new(ParseErrorKind::InvalidEscape, at))?;
                let octets = decoded.get_or_insert_with(Vec::new);
                octets.extend_from_slice(bytes.get(run..at).unwrap_or_default());
                octets.push(octet);
                at += 3;
                run = at;
            }
            Some(_) => return Err(ParseError::new(ParseErrorKind::Disallowed, at)),
        }
    }
}

/// The octet of the escape at `bytes[at]` when both its digits are lowercase hex.
#[cfg(feature = "alloc")]
fn lowercase_escape(bytes: &[u8], at: usize) -> Option<u8> {
    let digit = |offset: usize| match *bytes.get(at + offset)? {
        byte @ b'0'..=b'9' => Some(byte - b'0'),
        byte @ b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    };
    Some(digit(1)? << 4 | digit(2)?)
}

/// The offset in a Display String's input of its decoded octet `decoded`, counting each escape as one octet.
#[cfg(feature = "alloc")]
fn input_offset(bytes: &[u8], decoded: usize) -> usize {
    (0..decoded).fold(2, |at, _| at + if bytes.get(at) == Some(&b'%') { 3 } else { 1 })
}

/// Why a Display String did not parse, and the byte offset of the defect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ParseError {
    /// What is wrong.
    kind: ParseErrorKind,
    /// The byte offset of the defect in the input.
    index: usize,
}

impl Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{kind} at byte {index}", kind = self.kind, index = self.index)
    }
}

impl error::Error for ParseError {}

impl ParseError {
    /// The error of kind `kind` at byte `index`.
    #[cfg(feature = "alloc")]
    const fn new(kind: ParseErrorKind, index: usize) -> ParseError {
        ParseError { kind, index }
    }

    /// What is wrong.
    #[must_use]
    pub const fn kind(&self) -> ParseErrorKind {
        self.kind
    }

    /// The byte offset of the defect in the input.
    #[must_use]
    pub const fn index(&self) -> usize {
        self.index
    }
}

/// What makes an input no Display String.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ParseErrorKind {
    /// The input does not start with `%"`.
    NotDisplayString,
    /// A byte outside space and VCHAR.
    Disallowed,
    /// A `%` not followed by two lowercase hex digits.
    InvalidEscape,
    /// The input ends before the closing `"`.
    Unterminated,
    /// The decoded octets are not UTF-8; the offset is that of the first octet of the invalid sequence.
    InvalidUtf8,
}

impl Display for ParseErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseErrorKind::NotDisplayString => f.write_str("no `%\"` at the start"),
            ParseErrorKind::Disallowed => f.write_str("byte outside space and VCHAR"),
            ParseErrorKind::InvalidEscape => f.write_str("`%` not followed by two lowercase hex digits"),
            ParseErrorKind::Unterminated => f.write_str("no closing `\"`"),
            ParseErrorKind::InvalidUtf8 => f.write_str("invalid UTF-8"),
        }
    }
}

#[cfg(test)]
#[cfg(feature = "alloc")]
mod tests {
    use crate::rfc9651::{DISPLAY_STRING, ParseErrorKind, parse_display_string, serialize_display_string};
    use std::{
        borrow::Cow,
        string::{String, ToString},
    };

    #[test]
    fn printable_ascii_stays_except_percent_and_quote() {
        let printable: String = (0x20..0x7Fu8).map(char::from).collect();
        let encoded = DISPLAY_STRING.encode(&printable).to_string();
        assert_eq!(encoded.replace("%25", "").replace("%22", "").len(), printable.len() - 2);
        assert_eq!(serialize_display_string("\t\u{7F}").to_string(), r#"%"%09%7f""#);
    }

    #[test]
    fn parsing_borrows_unescaped_text_and_returns_the_rest() {
        assert!(matches!(parse_display_string(r#"%"abc"; x"#), Ok((Cow::Borrowed("abc"), "; x"))));
        assert_eq!(parse_display_string(r#"%"""#), Ok((Cow::Borrowed(""), "")));
    }

    #[test]
    fn defects_are_located() {
        let kind_at = |input: &str| parse_display_string(input).map(|_| ()).map_err(|error| (error.kind(), error.index()));
        assert_eq!(kind_at(r#""abc""#), Err((ParseErrorKind::NotDisplayString, 0)));
        assert_eq!(kind_at(r#"%"ab"#), Err((ParseErrorKind::Unterminated, 4)));
        assert_eq!(kind_at("%\"a\tb\""), Err((ParseErrorKind::Disallowed, 3)));
        assert_eq!(kind_at("%\"é\""), Err((ParseErrorKind::Disallowed, 2)));
        assert_eq!(kind_at(r#"%"%2""#), Err((ParseErrorKind::InvalidEscape, 2)));
        assert_eq!(kind_at(r#"%"%2G""#), Err((ParseErrorKind::InvalidEscape, 2)));
        assert_eq!(kind_at(r#"%"ab%c3%28""#), Err((ParseErrorKind::InvalidUtf8, 4)));
    }
}
