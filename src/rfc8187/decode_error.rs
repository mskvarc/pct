//! The error of octets that do not decode from their charset.

use core::{error::Error, fmt};

/// Why the octets of a value did not decode from its charset, and where.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DecodeError {
    /// What is wrong.
    kind: DecodeErrorKind,
    /// The offset of the first bad octet among the decoded octets.
    index: usize,
}

impl DecodeError {
    /// The error of kind `kind` at decoded octet `index`.
    pub(crate) const fn new(kind: DecodeErrorKind, index: usize) -> DecodeError {
        DecodeError { kind, index }
    }

    /// What is wrong.
    #[must_use]
    pub const fn kind(&self) -> DecodeErrorKind {
        self.kind
    }

    /// The offset of the first bad octet among the decoded octets, from [`ExtValue::octets`]; 0 for
    /// [`DecodeErrorKind::UnsupportedCharset`].
    ///
    /// [`ExtValue::octets`]: crate::rfc8187::ExtValue::octets
    #[must_use]
    pub const fn index(&self) -> usize {
        self.index
    }
}

// An unsupported charset has no bad octet, so its message leaves the offset out, which a format string cannot do.
impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            DecodeErrorKind::UnsupportedCharset => write!(f, "{}", self.kind),
            DecodeErrorKind::InvalidUtf8 | DecodeErrorKind::NonAscii | DecodeErrorKind::Malformed => write!(f, "{} at octet {}", self.kind, self.index),
        }
    }
}

impl Error for DecodeError {}

/// What keeps the octets of a value from decoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DecodeErrorKind {
    /// The crate does not decode the charset; the octets are still available.
    UnsupportedCharset,
    /// The octets are not strict UTF-8.
    InvalidUtf8,
    /// An octet from 0x80 in US-ASCII.
    NonAscii,
    /// The octets are malformed in a charset decoded through `encoding_rs`.
    Malformed,
}

impl fmt::Display for DecodeErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DecodeErrorKind::UnsupportedCharset => f.write_str("unsupported charset"),
            DecodeErrorKind::InvalidUtf8 => f.write_str("invalid UTF-8"),
            DecodeErrorKind::NonAscii => f.write_str("octet outside US-ASCII"),
            DecodeErrorKind::Malformed => f.write_str("octets malformed in the charset"),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::rfc8187::{DecodeError, DecodeErrorKind};
    use std::string::ToString;

    #[test]
    fn messages_give_the_offset_of_a_bad_octet() {
        assert_eq!(DecodeError::new(DecodeErrorKind::InvalidUtf8, 3).to_string(), "invalid UTF-8 at octet 3");
        assert_eq!(DecodeError::new(DecodeErrorKind::UnsupportedCharset, 0).to_string(), "unsupported charset");
    }
}
