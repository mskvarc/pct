//! RFC 3986 §6.2.2.2 percent-encoding normalization over any string.
//!
//! [`PctStr`](crate::PctStr) requires its escapes to decode to UTF-8. URIs and
//! IRIs do not: `%FF` is a valid octet, and a component may hold one byte of a
//! multi-byte character. This module only looks at syntax. An escape is `%`
//! followed by two hex digits, whatever it decodes to, and a `%` that does not
//! start an escape is passed through as literal text.
//!
//! ```
//! use pct::rfc3986::{Chunk, chunks};
//!
//! let normalized: Vec<u8> = chunks("a%7e%2f%FF%").flat_map(|c| c.as_bytes().to_vec()).collect();
//! assert_eq!(normalized, b"a~%2F%FF%");
//!
//! let mut parts = chunks("A%41%2f");
//! assert_eq!(parts.next(), Some(Chunk::Literal("A")));
//! assert_eq!(parts.next(), Some(Chunk::Decoded(b'A')));
//! assert_eq!(parts.next(), Some(Chunk::Encoded(*b"%2F")));
//! assert_eq!(parts.next(), None);
//! ```

use core::slice;

use crate::util::{HEX_VAL, find_percent};

/// One piece of a string in RFC 3986 §6.2.2.2 normal form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chunk<'a> {
    /// Text that holds no escape, copied as written.
    Literal(&'a str),
    /// An escaped unreserved octet (`ALPHA` / `DIGIT` / `-` / `.` / `_` /
    /// `~`), decoded.
    Decoded(u8),
    /// Any other escape: `%` and its two hex digits, uppercased.
    Encoded([u8; 3]),
}

impl Chunk<'_> {
    /// The bytes this chunk contributes to the normal form.
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Chunk::Literal(s) => s.as_bytes(),
            Chunk::Decoded(b) => slice::from_ref(b),
            Chunk::Encoded(e) => e,
        }
    }
}

/// Splits `s` into the chunks of its RFC 3986 §6.2.2.2 normal form.
///
/// Concatenating [`Chunk::as_bytes`] gives the normal form. Two strings are
/// equivalent under §6.2.2.2 exactly when those byte streams are equal.
pub fn chunks(s: &str) -> Chunks<'_> {
    Chunks { rest: s }
}

/// Iterator returned by [`chunks`].
#[derive(Debug, Clone)]
pub struct Chunks<'a> {
    rest: &'a str,
}

impl<'a> Iterator for Chunks<'a> {
    type Item = Chunk<'a>;

    fn next(&mut self) -> Option<Chunk<'a>> {
        let bytes = self.rest.as_bytes();
        if bytes.is_empty() {
            return None;
        }
        if let Some(escape) = escape_at(bytes, 0) {
            self.rest = &self.rest[3..];
            return Some(escape);
        }
        // Literal text runs up to the next `%` that starts an escape. A `%`
        // is ASCII, so every cut lands on a character boundary.
        let mut end = 1;
        while let Some(i) = find_percent(&bytes[end..]) {
            if escape_at(bytes, end + i).is_some() {
                end += i;
                let (literal, rest) = self.rest.split_at(end);
                self.rest = rest;
                return Some(Chunk::Literal(literal));
            }
            end += i + 1;
        }
        let literal = self.rest;
        self.rest = "";
        Some(Chunk::Literal(literal))
    }
}

impl core::iter::FusedIterator for Chunks<'_> {}

/// The escape starting at `bytes[i]`, if a `%` and two hex digits are there.
#[inline]
fn escape_at(bytes: &[u8], i: usize) -> Option<Chunk<'static>> {
    match bytes.get(i..i + 3) {
        Some(&[b'%', hi, lo]) => normalize_escape(hi, lo),
        _ => None,
    }
}

/// How the escape `%` `hi` `lo` normalizes, or `None` if `hi` and `lo` are
/// not both hex digits.
///
/// The single statement of the rule: [`chunks`] and the `*_rfc3986` methods of
/// [`PctStr`](crate::PctStr) all go through it.
#[inline]
pub(crate) fn normalize_escape(hi: u8, lo: u8) -> Option<Chunk<'static>> {
    let (h, l) = (HEX_VAL[hi as usize], HEX_VAL[lo as usize]);
    if h | l == 0xFF {
        return None;
    }
    let decoded = (h << 4) | l;
    Some(if is_unreserved(decoded) {
        Chunk::Decoded(decoded)
    } else {
        Chunk::Encoded([b'%', hi.to_ascii_uppercase(), lo.to_ascii_uppercase()])
    })
}

/// RFC 3986 §2.3 `unreserved`.
#[inline]
fn is_unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normal(s: &str) -> Vec<u8> {
        chunks(s).flat_map(|c| c.as_bytes().to_vec()).collect()
    }

    #[test]
    fn decodes_only_unreserved() {
        assert_eq!(normal("%7e%41%30%2D%2e%5F"), b"~A0-._");
        assert_eq!(normal("%2f%3a%25%20"), b"%2F%3A%25%20");
    }

    #[test]
    fn does_not_require_utf8() {
        assert_eq!(normal("%ff%c3"), b"%FF%C3");
        assert_eq!(normal("x%c3%a9y"), b"x%C3%A9y");
    }

    #[test]
    fn passes_through_what_is_not_an_escape() {
        for s in ["%", "%4", "a%", "%%41", "%g1", "100%", "%é"] {
            let expected: Vec<u8> = s.replace("%41", "A").into_bytes();
            assert_eq!(normal(s), expected, "{s:?}");
        }
    }

    #[test]
    fn literals_are_maximal_and_non_empty() {
        let parts: Vec<_> = chunks("ab%%7Ecd%").collect();
        assert_eq!(parts, [Chunk::Literal("ab%"), Chunk::Decoded(b'~'), Chunk::Literal("cd%")]);
        assert_eq!(chunks("").next(), None);
    }

    #[test]
    fn agrees_with_pct_str() {
        for s in ["%7Eb", "~b", "%2f", "%2F", "abc", "%2Fb", "%e2%82%acwat", "%41%42c"] {
            let p = crate::PctStr::new(s).unwrap();
            assert_eq!(normal(s), p.bytes_rfc3986().collect::<Vec<_>>(), "{s:?}");
        }
    }
}
