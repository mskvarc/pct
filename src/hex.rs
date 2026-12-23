//! Base16 digits as percent-encoding writes them (RFC 4648 section 8, RFC 3986 section 2.1).
//!
//! URI, IRI and URL libraries each carry these helpers, so the crate exports them.
//!
//! ```
//! use pct::{HexCase, hex};
//!
//! assert_eq!(hex::encode_byte(b' ', HexCase::Upper), *b"%20");
//! assert_eq!(hex::encode_byte(0xAB, HexCase::Lower), *b"%ab");
//! assert_eq!(hex::decode_pair(b'c', b'3'), Some(0xC3));
//! assert_eq!(hex::decode_pair(b'g', b'0'), None);
//! ```

use crate::HexCase;
use core::str;

/// Every escape `%00` to `%FF` with upper-case digits, the escape of byte `b` at `3 * b`. The check is evaluated when
/// the crate compiles, so a table that is not ASCII stops the build.
const UPPER_ESCAPES: &str = match str::from_utf8(&escape_table(HexCase::Upper)) {
    Ok(escapes) => escapes,
    Err(_) => panic!("the escape table is ASCII"),
};

/// Every escape `%00` to `%ff` with lower-case digits, the escape of byte `b` at `3 * b`, checked as
/// [`UPPER_ESCAPES`] is.
const LOWER_ESCAPES: &str = match str::from_utf8(&escape_table(HexCase::Lower)) {
    Ok(escapes) => escapes,
    Err(_) => panic!("the escape table is ASCII"),
};

/// The 256 escapes in `case`, as the bytes of one ASCII string.
const fn escape_table(case: HexCase) -> [u8; 768] {
    let mut table = [0; 768];
    let mut byte = 0u8;
    let mut rest = table.as_mut_slice();
    while let [percent, hi, lo, tail @ ..] = rest {
        [*percent, *hi, *lo] = encode_byte(byte, case);
        byte = byte.wrapping_add(1);
        rest = tail;
    }
    table
}

/// The hex digit for the nibble `nibble` (0 to 15) in `case`.
const fn digit(nibble: u8, case: HexCase) -> u8 {
    match (nibble, case) {
        (0..=9, HexCase::Upper | HexCase::Lower) => b'0' + nibble,
        (other, HexCase::Upper) => b'A' + other - 10,
        (other, HexCase::Lower) => b'a' + other - 10,
    }
}

/// The escape `%HH` of `byte`.
///
/// ```
/// use pct::{HexCase, hex};
///
/// assert_eq!(&hex::encode_byte(b'/', HexCase::Upper), b"%2F");
/// ```
#[must_use]
pub const fn encode_byte(byte: u8, case: HexCase) -> [u8; 3] {
    [b'%', digit(byte >> 4, case), digit(byte & 0xF, case)]
}

/// The value of the hex digit `digit`, in either case, or `None` if it is not one.
///
/// ```
/// use pct::hex;
///
/// assert_eq!(hex::decode_digit(b'b'), Some(11));
/// assert_eq!(hex::decode_digit(b'g'), None);
/// ```
#[must_use]
pub const fn decode_digit(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    }
}

/// The octet that the hex digits `hi` and `lo` stand for, in either case, or `None` if either is not a hex digit.
///
/// ```
/// use pct::hex;
///
/// assert_eq!(hex::decode_pair(b'2', b'F'), Some(b'/'));
/// assert_eq!(hex::decode_pair(b'2', b'G'), None);
/// ```
#[must_use]
pub const fn decode_pair(hi: u8, lo: u8) -> Option<u8> {
    match (decode_digit(hi), decode_digit(lo)) {
        (Some(hi), Some(lo)) => Some(hi << 4 | lo),
        (None, _) | (_, None) => None,
    }
}

/// Whether `byte` is a hex digit in either case.
pub(crate) const fn is_digit(byte: u8) -> bool {
    decode_digit(byte).is_some()
}

/// The octet of the escape `%` `hi` `lo`, whose digits are known to be hex digits.
///
/// Branch-free: the low nibble of an ASCII digit is its value, and a letter (bit 6 set) adds 9. Bytes that are not hex
/// digits give a meaningless octet, never a panic.
pub(crate) const fn decode_valid(hi: u8, lo: u8) -> u8 {
    const fn value(digit: u8) -> u8 {
        (digit & 0xF) + 9 * (digit >> 6 & 1)
    }
    value(hi) << 4 | value(lo)
}

/// The octet of the escape starting at `bytes[at]`, if `%HH` is there.
pub(crate) fn escape_at(bytes: &[u8], at: usize) -> Option<u8> {
    match bytes.get(at..)? {
        [b'%', hi, lo, ..] => decode_pair(*hi, *lo),
        _ => None,
    }
}

/// The escape `%HH` of `byte` as text borrowed from a static table.
pub(crate) fn escape_str(byte: u8, case: HexCase) -> Option<&'static str> {
    let table = match case {
        HexCase::Upper => UPPER_ESCAPES,
        HexCase::Lower => LOWER_ESCAPES,
    };
    let at = 3 * usize::from(byte);
    table.get(at..at + 3)
}

#[cfg(test)]
mod tests {
    use crate::{
        HexCase,
        hex::{decode_digit, decode_pair, decode_valid, encode_byte, escape_at, escape_str, is_digit},
    };

    #[test]
    fn every_byte_round_trips_through_both_cases() {
        for byte in 0..=255u8 {
            for case in [HexCase::Upper, HexCase::Lower] {
                let [_, hi, lo] = encode_byte(byte, case);
                assert_eq!(escape_str(byte, case).map(str::as_bytes), Some(&encode_byte(byte, case)[..]));
                assert_eq!(decode_pair(hi, lo), Some(byte));
                assert_eq!(decode_valid(hi, lo), byte);
            }
        }
    }

    #[test]
    fn only_the_twenty_two_hex_digits_are_digits() {
        let digits: Vec<u8> = (0..=255u8).filter(|&byte| is_digit(byte)).collect();
        assert_eq!(digits, b"0123456789ABCDEFabcdef");
        assert_eq!(decode_digit(b'f'), Some(15));
        assert_eq!(decode_pair(b'0', b'g'), None);
    }

    #[test]
    fn escape_at_reads_only_a_complete_escape() {
        assert_eq!(escape_at(b"a%2Fb", 1), Some(b'/'));
        assert_eq!(escape_at(b"a%2", 1), None);
        assert_eq!(escape_at(b"a%2F", 0), None);
        assert_eq!(escape_at(b"a", 5), None);
    }
}
