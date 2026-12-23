//! RFC 3986 percent-encoding normalization (section 6.2.2.1 and 6.2.2.2) of any string, validated or not.
//!
//! A `%` that starts no escape is not valid RFC 3986 syntax, and it normalizes to `%25`, the escape of `%` itself. The
//! normal form then holds only valid escapes and is its own normal form: were the `%` kept, `%%34%31` would normalize
//! to `%41`, and that to `A`.

use crate::{
    Normalizer,
    equivalence::normalizer::{Piece, Pieces},
};
#[cfg(feature = "alloc")]
use crate::{Pct, pct::from_valid};
#[cfg(feature = "alloc")]
use alloc::{borrow::Cow, string::String};
use core::{iter::FusedIterator, slice};

/// One piece of a string in RFC 3986 normal form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chunk<'a> {
    /// Text without escapes, as written.
    Literal(&'a str),
    /// The escape of an `unreserved` octet, decoded.
    Decoded(u8),
    /// Any other escape, `%` and two upper-case hex digits. A `%` that starts no escape is `%25`.
    Encoded([u8; 3]),
}

impl Chunk<'_> {
    /// The bytes the chunk adds to the normal form.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8] {
        match self {
            Chunk::Literal(text) => text.as_bytes(),
            Chunk::Decoded(byte) => slice::from_ref(byte),
            Chunk::Encoded(escape) => escape,
        }
    }
}

/// The chunks of the RFC 3986 normal form of a string. Two strings are equivalent under section 6.2.2.2 exactly when
/// the bytes of their chunks are equal. They are the pieces of [`Normalizer::RFC3986`], read by the lexer that
/// normalizes valid strings, so the two normal forms agree.
///
/// ```
/// use pct::rfc3986::{Chunk, Chunks};
///
/// let mut chunks = Chunks::new("A%41%2f%");
/// assert_eq!(chunks.next(), Some(Chunk::Literal("A")));
/// assert_eq!(chunks.next(), Some(Chunk::Decoded(b'A')));
/// assert_eq!(chunks.next(), Some(Chunk::Encoded(*b"%2F")));
/// assert_eq!(chunks.next(), Some(Chunk::Encoded(*b"%25")));
/// assert_eq!(chunks.next(), None);
/// ```
#[derive(Clone, Debug)]
pub struct Chunks<'a> {
    /// The pieces of the normal form still to come.
    pieces: Pieces<'a, true>,
}

impl<'a> Chunks<'a> {
    /// The chunks of `text`.
    #[must_use]
    pub const fn new(text: &'a str) -> Chunks<'a> {
        Chunks {
            pieces: Pieces::new(text, Normalizer::RFC3986),
        }
    }
}

impl<'a> Iterator for Chunks<'a> {
    type Item = Chunk<'a>;

    fn next(&mut self) -> Option<Chunk<'a>> {
        Some(match self.pieces.next()? {
            Piece::Literal(text) => Chunk::Literal(text),
            Piece::Decoded(c) => {
                // The RFC 3986 normalizer decodes `unreserved` alone, which is ASCII, so the character is one byte.
                debug_assert!(c.is_ascii(), "RFC 3986 decoded {c:?}");
                Chunk::Decoded(c as u8)
            }
            Piece::Encoded(escape) => Chunk::Encoded(escape),
        })
    }
}

impl FusedIterator for Chunks<'_> {}

/// The RFC 3986 normal form of `text`, borrowed when `text` is already normal.
///
/// ```
/// assert_eq!(
///     pct::rfc3986::normalize_lenient("a%7e%2f%FF%").as_str(),
///     "a~%2F%FF%25"
/// );
/// ```
#[cfg(feature = "alloc")]
#[must_use]
pub fn normalize_lenient(text: &str) -> Cow<'_, Pct> {
    let bytes = text.as_bytes();
    let mut at = 0;
    let normal = Chunks::new(text).all(|chunk| {
        let piece = chunk.as_bytes();
        let same = bytes.get(at..at + piece.len()) == Some(piece);
        at += piece.len();
        same
    });
    // Text equal to its normal form holds no `%` that starts no escape, so it is valid.
    if normal {
        return Cow::Borrowed(Pct::cast(text));
    }
    let mut out = String::with_capacity(text.len());
    for chunk in Chunks::new(text) {
        match chunk {
            Chunk::Literal(literal) => out.push_str(literal),
            Chunk::Decoded(byte) => out.push(char::from(byte)),
            Chunk::Encoded(escape) => out.extend(escape.iter().copied().map(char::from)),
        }
    }
    Cow::Owned(from_valid(out))
}

#[cfg(test)]
#[cfg(feature = "alloc")]
mod tests {
    use crate::{
        Pct,
        rfc3986::{Chunk, Chunks, normalize_lenient},
    };
    use std::borrow::Cow;

    #[test]
    fn a_percent_that_starts_no_escape_becomes_percent_25() {
        for (input, expected) in [
            ("%", "%25"),
            ("%4", "%254"),
            ("a%", "a%25"),
            ("%%41", "%25A"),
            ("%g1", "%25g1"),
            ("%é", "%25é"),
            ("%%34%31", "%2541"),
        ] {
            assert_eq!(normalize_lenient(input).as_str(), expected, "{input:?}");
        }
    }

    #[test]
    fn literals_are_maximal_and_never_empty() {
        let chunks: Vec<Chunk<'_>> = Chunks::new("ab%%7Ecd%").collect();
        assert_eq!(
            chunks,
            [
                Chunk::Literal("ab"),
                Chunk::Encoded(*b"%25"),
                Chunk::Decoded(b'~'),
                Chunk::Literal("cd"),
                Chunk::Encoded(*b"%25")
            ]
        );
    }

    #[test]
    fn the_normal_form_is_idempotent() {
        const POOL: &[char] = &['%', '%', '%', '2', '5', '4', '1', 'e', 'E', 'f', 'g', '7', 'a', 'é', '/'];
        let mut state: u32 = 0x0bad_cafe;
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            usize::try_from(state >> 8).unwrap()
        };
        for _ in 0..20_000 {
            let text: String = (0..next() % 24).map(|_| POOL[next() % POOL.len()]).collect();
            let once = normalize_lenient(&text).into_owned();
            assert_eq!(normalize_lenient(once.as_str()).as_str(), once.as_str(), "{text:?}");
        }
    }

    #[test]
    fn normal_text_is_borrowed_escapes_included() {
        for text in ["", "abc", "%2F", "a%2Fb%C3%A9%FF", "%25"] {
            assert!(matches!(normalize_lenient(text), Cow::Borrowed(_)), "{text:?}");
        }
        for text in ["%2f", "%7E", "%", "a%zz"] {
            assert!(matches!(normalize_lenient(text), Cow::Owned(_)), "{text:?}");
        }
    }

    #[test]
    fn agrees_with_the_normalization_of_valid_strings() {
        for text in ["%7Eb", "~b", "%2f", "abc", "%e2%82%acwat", "%41%42c"] {
            let pct = Pct::new(text).unwrap();
            assert_eq!(normalize_lenient(text).as_bytes(), pct.normalized_bytes().collect::<Vec<u8>>(), "{text:?}");
        }
    }
}
