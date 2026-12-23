//! The errors of the core types: why a string is not a valid [`Pct`](crate::Pct), an output buffer too small for a
//! result, and an input a constructor refused, given back with the reason so that an owned input is not lost.

use core::{error, fmt};

/// Why a string is not a valid [`Pct`](crate::Pct), and where.
///
/// ```
/// use pct::{ErrorKind, Pct};
///
/// let error = Pct::new("100%").unwrap_err();
/// assert_eq!((error.kind(), error.index()), (ErrorKind::InvalidEscape, 3));
/// assert_eq!(
///     error.to_string(),
///     "`%` not followed by two hex digits at byte 3"
/// );
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Error {
    /// What is wrong.
    kind: ErrorKind,
    /// The byte offset of the problem in the input.
    index: usize,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{kind} at byte {index}", kind = self.kind, index = self.index)
    }
}

impl error::Error for Error {}

/// What makes a string not a valid [`Pct`](crate::Pct).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// A `%` not followed by two hex digits; the index is the `%`.
    InvalidEscape,
    /// A character outside the set a constructor checks against; the index is its first byte.
    Disallowed,
    /// Input bytes that are not UTF-8; the index is where the valid prefix ends.
    InvalidUtf8,
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorKind::InvalidEscape => f.write_str("`%` not followed by two hex digits"),
            ErrorKind::Disallowed => f.write_str("character not allowed unescaped"),
            ErrorKind::InvalidUtf8 => f.write_str("invalid UTF-8"),
        }
    }
}

impl Error {
    /// The error `kind` at byte `index`.
    pub(crate) const fn new(kind: ErrorKind, index: usize) -> Error {
        Error { kind, index }
    }

    /// What is wrong.
    #[must_use]
    pub const fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// The byte offset of the problem in the input.
    #[must_use]
    pub const fn index(&self) -> usize {
        self.index
    }
}

/// An output buffer shorter than the result, with the length the result needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BufferTooSmall {
    /// The length the result needs.
    required: usize,
}

impl fmt::Display for BufferTooSmall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "output buffer too small: {required} bytes needed", required = self.required)
    }
}

impl error::Error for BufferTooSmall {}

impl BufferTooSmall {
    /// A buffer shorter than `required`.
    pub(crate) const fn new(required: usize) -> BufferTooSmall {
        BufferTooSmall { required }
    }

    /// The length the buffer needs.
    #[must_use]
    pub const fn required(&self) -> usize {
        self.required
    }
}

/// An input that a constructor refused, given back with the error `E` that says why.
///
/// [`PctBuf::from_string`](crate::PctBuf::from_string) returns a `Rejected<String>`, so the allocation is not lost.
/// `Display` shows the error alone; a message for a reader of the input can add the input.
///
/// ```
/// use pct::PctBuf;
///
/// let refused = PctBuf::from_string(String::from("50%"))
///     .err()
///     .ok_or("accepted")?;
/// assert_eq!(refused.error().index(), 2);
/// assert_eq!(
///     refused.to_string(),
///     "`%` not followed by two hex digits at byte 2"
/// );
/// assert_eq!(refused.into_input(), "50%");
/// # Ok::<(), &str>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rejected<S, E = Error> {
    /// The input as given.
    input: S,
    /// Why it was refused.
    error: E,
}

impl<S, E: fmt::Display> fmt::Display for Rejected<S, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.error, f)
    }
}

impl<S: fmt::Debug, E: fmt::Debug + fmt::Display> error::Error for Rejected<S, E> {}

impl<S, E> Rejected<S, E> {
    /// The input `input`, refused for `error`.
    #[cfg(feature = "alloc")]
    pub(crate) const fn new(input: S, error: E) -> Rejected<S, E> {
        Rejected { input, error }
    }

    /// The input as given.
    #[must_use]
    pub const fn input(&self) -> &S {
        &self.input
    }

    /// The input as given, returned to the caller.
    #[must_use]
    pub fn into_input(self) -> S {
        self.input
    }
}

impl<S, E: Copy> Rejected<S, E> {
    /// Why the input was refused.
    #[must_use]
    pub const fn error(&self) -> E {
        self.error
    }
}

#[cfg(test)]
mod tests {
    use crate::{BufferTooSmall, Error, ErrorKind};

    #[test]
    fn messages_name_the_fault_and_its_offset() {
        assert_eq!(Error::new(ErrorKind::Disallowed, 4).to_string(), "character not allowed unescaped at byte 4");
        assert_eq!(Error::new(ErrorKind::InvalidUtf8, 0).to_string(), "invalid UTF-8 at byte 0");
        assert_eq!(BufferTooSmall::new(9).to_string(), "output buffer too small: 9 bytes needed");
    }
}
