//! The iterators over a [`Pct`]: its decoded octets and its parts between delimiters.

use crate::{Pct, hex};
use core::iter::FusedIterator;

/// The decoded octets of a [`Pct`], produced lazily by [`Pct::decoded_bytes`], from either end.
#[derive(Clone, Debug)]
pub struct DecodedBytes<'a> {
    /// What is left to decode; its escapes are all valid.
    rest: &'a [u8],
}

impl<'a> DecodedBytes<'a> {
    /// The octets of `encoded`, whose escapes are all valid.
    pub(crate) const fn new(encoded: &'a [u8]) -> DecodedBytes<'a> {
        DecodedBytes { rest: encoded }
    }
}

impl Iterator for DecodedBytes<'_> {
    type Item = u8;

    fn next(&mut self) -> Option<u8> {
        let (byte, rest) = match self.rest {
            [b'%', hi, lo, rest @ ..] => (hex::decode_valid(*hi, *lo), rest),
            [byte, rest @ ..] => (*byte, rest),
            [] => return None,
        };
        self.rest = rest;
        Some(byte)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.rest.len().div_ceil(3), Some(self.rest.len()))
    }
}

impl DoubleEndedIterator for DecodedBytes<'_> {
    fn next_back(&mut self) -> Option<u8> {
        let (byte, rest) = match self.rest {
            [rest @ .., b'%', hi, lo] => (hex::decode_valid(*hi, *lo), rest),
            [rest @ .., byte] => (*byte, rest),
            [] => return None,
        };
        self.rest = rest;
        Some(byte)
    }
}

impl FusedIterator for DecodedBytes<'_> {}

/// The parts of a [`Pct`] between unescaped delimiters, from [`Pct::split`].
#[derive(Clone, Debug)]
pub struct Split<'a> {
    /// What is left; `None` after the last part.
    rest: Option<&'a Pct>,
    /// The byte that splits.
    delimiter: u8,
}

impl<'a> Split<'a> {
    /// The parts of `pct` between unescaped `delimiter`s.
    pub(crate) const fn new(pct: &'a Pct, delimiter: u8) -> Split<'a> {
        Split { rest: Some(pct), delimiter }
    }
}

impl<'a> Iterator for Split<'a> {
    type Item = &'a Pct;

    fn next(&mut self) -> Option<&'a Pct> {
        let rest = self.rest?;
        let (part, after) = match rest.split_once(self.delimiter) {
            Some((part, after)) => (part, Some(after)),
            None => (rest, None),
        };
        self.rest = after;
        Some(part)
    }
}

impl FusedIterator for Split<'_> {}

#[cfg(test)]
mod tests {
    use crate::Pct;

    #[test]
    fn bytes_decode_from_both_ends_and_meet_in_the_middle() {
        let pct = Pct::new("a%41%42b").unwrap();
        let mut bytes = pct.decoded_bytes();
        assert_eq!(bytes.size_hint(), (3, Some(8)));
        assert_eq!(
            (bytes.next(), bytes.next_back(), bytes.next_back(), bytes.next()),
            (Some(b'a'), Some(b'b'), Some(b'B'), Some(b'A'))
        );
        assert_eq!((bytes.next(), bytes.next_back()), (None, None));
    }

    #[test]
    fn split_never_cuts_an_escape() {
        let pct = Pct::new("1%41A%2A1").unwrap();
        let parts: Vec<&str> = pct.split(b'A').map(Pct::as_str).collect();
        assert_eq!(parts, ["1%41", "%2A1"]);
        assert_eq!(pct.split(b'%').count(), 1);
        assert_eq!(pct.split(0xC3).count(), 1);
        assert_eq!(Pct::new("").unwrap().split(b'/').count(), 1);
    }
}
