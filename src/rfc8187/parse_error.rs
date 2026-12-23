//! The error of a text that is not an extended value, and the refused text returned with it.

use crate::ErrorKind;
use core::{error, fmt};

/// Why a text is not an extended value, and the byte offset of the defect in the whole text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ParseError {
    /// What is wrong.
    kind: ParseErrorKind,
    /// The byte offset of the defect in the whole text, quotes included.
    index: usize,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{kind} at byte {index}", kind = self.kind, index = self.index)
    }
}

impl error::Error for ParseError {}

impl ParseError {
    /// The error of kind `kind` at byte `index`.
    pub(crate) const fn new(kind: ParseErrorKind, index: usize) -> ParseError {
        ParseError { kind, index }
    }

    /// What is wrong.
    #[must_use]
    pub const fn kind(&self) -> ParseErrorKind {
        self.kind
    }

    /// The byte offset of the defect in the text.
    #[must_use]
    pub const fn index(&self) -> usize {
        self.index
    }
}

/// What makes a text no extended value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ParseErrorKind {
    /// The text is a quoted-string, which section 3.2.2 rules out.
    Quoted,
    /// A quoted text without its closing `"`.
    UnterminatedQuote,
    /// The text has fewer than two `'`; the offset is the end of the text.
    MissingDelimiter,
    /// The charset is empty.
    EmptyCharset,
    /// A character that no charset name holds.
    InvalidCharset,
    /// The language is no well-formed RFC 5646 tag; the offset is that of its first defect.
    InvalidLanguage,
    /// A `%` in the value that is not followed by two hex digits.
    InvalidEscape,
    /// A character the value may not hold unescaped.
    Disallowed,
}

impl ParseErrorKind {
    /// The kind of an error of [`Pct::new_in`](crate::Pct::new_in) in a value, or in an extended section of an RFC 2231
    /// value.
    pub(crate) const fn of_value(kind: ErrorKind) -> ParseErrorKind {
        match kind {
            ErrorKind::InvalidEscape => ParseErrorKind::InvalidEscape,
            ErrorKind::Disallowed | ErrorKind::InvalidUtf8 => ParseErrorKind::Disallowed,
        }
    }
}

impl fmt::Display for ParseErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseErrorKind::Quoted => f.write_str("quoted-string"),
            ParseErrorKind::UnterminatedQuote => f.write_str("no closing `\"`"),
            ParseErrorKind::MissingDelimiter => f.write_str("missing `'`"),
            ParseErrorKind::EmptyCharset => f.write_str("empty charset"),
            ParseErrorKind::InvalidCharset => f.write_str("character not allowed in a charset"),
            ParseErrorKind::InvalidLanguage => f.write_str("malformed language tag"),
            ParseErrorKind::InvalidEscape => f.write_str("`%` not followed by two hex digits"),
            ParseErrorKind::Disallowed => f.write_str("character not allowed in a value"),
        }
    }
}
