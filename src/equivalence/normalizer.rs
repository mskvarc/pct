//! Percent-encoding normalization: which escapes become literal text, upper-case hex for the escapes that stay, and
//! optional lower case for case-insensitive components.
//!
//! RFC 3986 section 6.2.2.1 and 6.2.2.2 define the normalization for URIs, and RFC 3987 section 5.3.2.3 applies it to
//! IRIs. One pass does everything, so the result is its own normal form.

use crate::{HexCase, Set, hex, rfc3986, scan::find_percent};
#[cfg(feature = "alloc")]
use alloc::string::String;
use core::iter::FusedIterator;

/// Whether a normalizer lowers the case of ASCII letters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AsciiCase {
    /// Letters keep their case, as in most URI components.
    #[default]
    Preserve,
    /// Letters become lower case, literal and decoded alike, as for a host (RFC 3986 section 6.2.2.1).
    Lower,
}

/// A percent-encoding normalization: the set of characters whose escapes are decoded, and the [`AsciiCase`].
///
/// An escape is decoded when the set keeps its character. Outside ASCII that takes a run of escapes that is strict
/// UTF-8 (no overlong form, no surrogate) for a character the set's [`NonAscii`](crate::NonAscii) policy keeps. The
/// bidirectional formatting characters of RFC 3987 section 4.1 are never decoded. Every escape that stays gets
/// upper-case hex digits.
///
/// ```
/// use pct::{AsciiCase, Normalizer, Pct, rfc3987};
///
/// let host = Normalizer::RFC3986.with_ascii_case(AsciiCase::Lower);
/// assert_eq!(
///     Pct::new("Ex%41mple")?.normalize_with(&host).as_str(),
///     "example"
/// );
///
/// let iri = Normalizer::RFC3986.with_decode_set(rfc3987::IUNRESERVED);
/// assert_eq!(
///     Pct::new("caf%c3%a9%2f")?.normalize_with(&iri).as_str(),
///     "café%2F"
/// );
/// # Ok::<(), pct::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Normalizer {
    /// The characters whose escapes are decoded.
    decode: Set,
    /// What happens to the case of ASCII letters.
    case: AsciiCase,
}

impl Normalizer {
    /// RFC 3986 section 6.2.2: escapes of `unreserved` decoded, every other escape in upper-case hex.
    pub const RFC3986: Normalizer = Normalizer {
        decode: rfc3986::UNRESERVED,
        case: AsciiCase::Preserve,
    };

    /// The normalizer decoding the escapes of the characters in `set`.
    ///
    /// Decoding a reserved character changes what the string means: RFC 3986 section 2.2 says that `a%2Fb` and `a/b`,
    /// or `a%3Ab` and `a:b`, are not equivalent. A set that holds only characters whose escapes mean the same as the
    /// characters, such as [`rfc3986::UNRESERVED`] or [`rfc3987::IUNRESERVED`](crate::rfc3987::IUNRESERVED), keeps
    /// the meaning; any wider set is an equivalence of the caller's own protocol.
    ///
    /// ```
    /// use pct::{Normalizer, Pct, rfc3987};
    ///
    /// let iri = Normalizer::RFC3986.with_decode_set(rfc3987::IUNRESERVED);
    /// assert_eq!(
    ///     Pct::new("caf%C3%A9%3A%2F")?.normalize_with(&iri).as_str(),
    ///     "café%3A%2F"
    /// );
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub const fn with_decode_set(self, set: Set) -> Normalizer {
        Normalizer { decode: set, ..self }
    }

    /// The normalizer treating ASCII letters as `case` says.
    ///
    /// ```
    /// use pct::{AsciiCase, Normalizer, Pct};
    ///
    /// let host = Normalizer::RFC3986.with_ascii_case(AsciiCase::Lower);
    /// assert_eq!(
    ///     Pct::new("WWW.Example.COM")?.normalize_with(&host).as_str(),
    ///     "www.example.com"
    /// );
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub const fn with_ascii_case(self, case: AsciiCase) -> Normalizer {
        Normalizer { case, ..self }
    }

    /// The characters whose escapes are decoded.
    #[must_use]
    pub const fn decode_set(&self) -> &Set {
        &self.decode
    }

    /// What happens to the case of ASCII letters.
    #[must_use]
    pub const fn ascii_case(&self) -> AsciiCase {
        self.case
    }

    /// `byte` in the normal case: the one place that applies [`AsciiCase`] to a byte of text or a decoded octet.
    const fn cased(&self, byte: u8) -> u8 {
        match self.case {
            AsciiCase::Preserve => byte,
            AsciiCase::Lower => byte.to_ascii_lowercase(),
        }
    }

    /// Whether every escape of `bytes`, whose escapes are all valid, is in normal form: upper-case hex digits, and no
    /// escape that this normalizer decodes. With letters' case preserved, text between escapes is already normal, so
    /// this answers for the whole string a search per escape, where the normal form would be built a byte at a time.
    pub(crate) fn escapes_are_normal(&self, bytes: &[u8]) -> bool {
        let mut at = 0;
        while let Some(found) = bytes.get(at..).and_then(find_percent) {
            let start = at + found;
            let Some(&[percent, hi, lo]) = bytes.get(start..start + 3) else {
                return false;
            };
            let octet = hex::decode_valid(hi, lo);
            if hex::encode_byte(octet, HexCase::Upper) != [percent, hi, lo] {
                return false;
            }
            if self.decode.decodable(octet, bytes, start).is_some() {
                return false;
            }
            at = start + 3;
        }
        true
    }

    /// Appends `text` to `out` in the normal case, as [`cased`](Normalizer::cased) puts each of its bytes.
    #[cfg(feature = "alloc")]
    pub(crate) fn push_cased(&self, out: &mut String, text: &str) {
        let start = out.len();
        out.push_str(text);
        if self.case == AsciiCase::Lower
            && let Some(added) = out.get_mut(start..)
        {
            added.make_ascii_lowercase();
        }
    }
}

// The default is the RFC 3986 normalization, not the empty decode set a derive would give.
impl Default for Normalizer {
    /// [`Normalizer::RFC3986`].
    fn default() -> Normalizer {
        Normalizer::RFC3986
    }
}

/// A piece of the normal form of a percent-encoded string. The variants are named as those of
/// [`rfc3986::Chunk`](crate::rfc3986::Chunk), the public pieces of the RFC 3986 normal form of any string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Piece<'a> {
    /// Text without escapes, from the input, still to be put in the normal case.
    Literal(&'a str),
    /// A decoded character, in the normal case.
    Decoded(char),
    /// An escape that stays, with upper-case hex digits. A `%` that starts no escape, in lenient input, is `%25`.
    Encoded([u8; 3]),
}

/// The pieces of the normal form of a percent-encoded string: the one lexer of normalization. With `LENIENT`, the
/// string may hold a `%` that starts no escape, which becomes `%25`; without it, its escapes are all valid.
#[derive(Clone, Debug)]
pub(crate) struct Pieces<'a, const LENIENT: bool> {
    /// What is left of the input.
    rest: &'a str,
    /// The normalization the pieces follow.
    normalizer: Normalizer,
}

impl<'a, const LENIENT: bool> Pieces<'a, LENIENT> {
    /// The pieces of `text` under `normalizer`.
    pub(crate) const fn new(text: &'a str, normalizer: Normalizer) -> Pieces<'a, LENIENT> {
        Pieces { rest: text, normalizer }
    }
}

impl<'a, const LENIENT: bool> Iterator for Pieces<'a, LENIENT> {
    type Item = Piece<'a>;

    fn next(&mut self) -> Option<Piece<'a>> {
        let bytes = self.rest.as_bytes();
        let (piece, len) = match bytes {
            [] => return None,
            &[b'%', hi, lo, ..] if !LENIENT => self.escape(hex::decode_valid(hi, lo), bytes),
            [b'%', ..] => match hex::escape_at(bytes, 0) {
                Some(octet) => self.escape(octet, bytes),
                None => (Piece::Encoded(*b"%25"), 1),
            },
            [_, ..] => {
                // A `%` is ASCII, so the cut lands on a character boundary.
                let end = find_percent(bytes).unwrap_or(bytes.len());
                (Piece::Literal(self.rest.get(..end)?), end)
            }
        };
        self.rest = self.rest.get(len..)?;
        Some(piece)
    }
}

impl<const LENIENT: bool> Pieces<'_, LENIENT> {
    /// The piece of the escape at the start of `bytes`, which spells `octet`, and the length of the input it takes: the
    /// character it starts, decoded, when the normalizer decodes it, or the escape with upper-case hex digits.
    fn escape(&self, octet: u8, bytes: &[u8]) -> (Piece<'static>, usize) {
        match self.normalizer.decode.decodable(octet, bytes, 0) {
            // One escape spells an ASCII character, `octet` itself, whose case the normalizer may change.
            Some((_, 3)) => (Piece::Decoded(char::from(self.normalizer.cased(octet))), 3),
            Some((c, len)) => (Piece::Decoded(c), len),
            None => (Piece::Encoded(hex::encode_byte(octet, HexCase::Upper)), 3),
        }
    }
}

impl<const LENIENT: bool> FusedIterator for Pieces<'_, LENIENT> {}

/// The bytes of the normal form of a [`Pct`](crate::Pct), produced lazily, for comparing and hashing without
/// allocating. Returned by [`Pct::normalized_bytes`](crate::Pct::normalized_bytes).
#[derive(Clone, Debug)]
pub struct NormalizedBytes<'a> {
    /// The pieces still to come.
    pieces: Pieces<'a, false>,
    /// The bytes of the current piece that are still to come.
    pending: [u8; 4],
    /// Where the pending bytes start in `pending`.
    start: usize,
    /// Where the pending bytes end in `pending`.
    end: usize,
    /// The rest of the current text piece.
    text: &'a [u8],
}

impl<'a> NormalizedBytes<'a> {
    /// The normal form of `text`, whose escapes are all valid, under `normalizer`.
    pub(crate) const fn new(text: &'a str, normalizer: Normalizer) -> NormalizedBytes<'a> {
        NormalizedBytes {
            pieces: Pieces::new(text, normalizer),
            pending: [0; 4],
            start: 0,
            end: 0,
            text: &[],
        }
    }
}

impl Iterator for NormalizedBytes<'_> {
    type Item = u8;

    fn next(&mut self) -> Option<u8> {
        loop {
            if let [byte, rest @ ..] = self.text {
                self.text = rest;
                return Some(self.pieces.normalizer.cased(*byte));
            }
            if self.start < self.end {
                let byte = self.pending.get(self.start).copied();
                self.start += 1;
                return byte;
            }
            match self.pieces.next()? {
                Piece::Literal(text) => self.text = text.as_bytes(),
                Piece::Encoded([percent, hi, lo]) => {
                    self.pending = [percent, hi, lo, 0];
                    (self.start, self.end) = (0, 3);
                }
                Piece::Decoded(c) => {
                    self.end = c.encode_utf8(&mut self.pending).len();
                    self.start = 0;
                }
            }
        }
    }
}

impl FusedIterator for NormalizedBytes<'_> {}

#[cfg(test)]
mod tests {
    use crate::{
        AsciiCase,
        NonAscii,
        Normalizer,
        equivalence::normalizer::{NormalizedBytes, Piece, Pieces},
        rfc3986,
        rfc3987,
    };

    /// The normal form of `text` under `normalizer`, as text.
    fn normal(text: &str, normalizer: Normalizer) -> String {
        String::from_utf8(NormalizedBytes::new(text, normalizer).collect()).unwrap()
    }

    #[test]
    fn rfc3986_decodes_unreserved_and_uppercases_the_rest() {
        assert_eq!(normal("%7e%41%30%2D%2e%5F", Normalizer::RFC3986), "~A0-._");
        assert_eq!(normal("%2f%3a%25%20", Normalizer::RFC3986), "%2F%3A%25%20");
        assert_eq!(normal("%ff%c3%a9", Normalizer::RFC3986), "%FF%C3%A9");
        assert_eq!(normal("Ab%2fC", Normalizer::RFC3986), "Ab%2FC");
    }

    #[test]
    fn lower_case_applies_to_literal_and_decoded_letters_in_one_pass() {
        let host = Normalizer::RFC3986.with_ascii_case(AsciiCase::Lower);
        assert_eq!(normal("%ff%41BC", host), "%FFabc");
        assert_eq!(normal(&normal("%ff%41BC", host), host), "%FFabc");
    }

    #[test]
    fn iri_normalization_decodes_strict_utf8_for_kept_characters_only() {
        let iri = Normalizer::RFC3986.with_decode_set(rfc3987::IUNRESERVED);
        assert_eq!(normal("%c3%a9%E2%80%8E%ee%80%80", iri), "é%E2%80%8E%EE%80%80");
        assert_eq!(normal("%C0%AF%c3", iri), "%C0%AF%C3");
        let any = Normalizer::RFC3986.with_decode_set(rfc3986::UNRESERVED.with_non_ascii(NonAscii::Keep));
        assert_eq!(normal("%ee%80%80%E2%80%8F", any), "\u{E000}%E2%80%8F");
    }

    #[test]
    fn pieces_keep_text_runs_whole() {
        let pieces: Vec<Piece<'_>> = Pieces::<false>::new("ab%2fcd%41", Normalizer::RFC3986).collect();
        assert_eq!(
            pieces,
            [Piece::Literal("ab"), Piece::Encoded(*b"%2F"), Piece::Literal("cd"), Piece::Decoded('A')]
        );
        let lenient: Vec<Piece<'_>> = Pieces::<true>::new("%%41%4", Normalizer::RFC3986).collect();
        assert_eq!(
            lenient,
            [Piece::Encoded(*b"%25"), Piece::Decoded('A'), Piece::Encoded(*b"%25"), Piece::Literal("4")]
        );
    }
}
