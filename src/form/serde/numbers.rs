//! Numbers and flags from the bytes of a field: as written where they are digits alone, and by `FromStr` otherwise.

use crate::form::{Field, serde::DeserializeError};
use core::{fmt, str::FromStr};
use serde::de;

/// What the `FromStr` of `T` reads from the decoded text of `field`, whose message is the error.
pub(crate) fn parsed<T: FromStr<Err: fmt::Display>>(field: Field<'_>) -> Result<T, DeserializeError> {
    field.decode_utf8_lossy().parse().map_err(de::Error::custom)
}

/// The `bool` of `field`: `true` or `false` as written, and whatever else as its `FromStr` reads it, which is the
/// same for these two and the error for the rest.
pub(crate) fn flag(field: Field<'_>) -> Result<bool, DeserializeError> {
    match field.raw() {
        b"true" => Ok(true),
        b"false" => Ok(false),
        _ => parsed(field),
    }
}

/// The unsigned integer of `field`: the number that its bytes spell as written when they are digits alone and it fits
/// a `T`, and whatever else as the `FromStr` of `T` reads it, which is the same for such a number and has the message
/// for the rest.
pub(crate) fn unsigned<T: TryFrom<u64> + FromStr<Err: fmt::Display>>(field: Field<'_>) -> Result<T, DeserializeError> {
    match digits(field.raw()).and_then(|number| T::try_from(number).ok()) {
        Some(number) => Ok(number),
        None => parsed(field),
    }
}

/// The signed integer of `field`, as [`unsigned`] reads an unsigned one, with one `-` before the digits too.
pub(crate) fn signed<T: TryFrom<i64> + FromStr<Err: fmt::Display>>(field: Field<'_>) -> Result<T, DeserializeError> {
    let written = match field.raw() {
        [b'-', rest @ ..] => digits(rest).and_then(|number| i64::try_from(number).ok()).map(|number| -number),
        whole => digits(whole).and_then(|number| i64::try_from(number).ok()),
    };
    match written.and_then(|number| T::try_from(number).ok()) {
        Some(number) => Ok(number),
        None => parsed(field),
    }
}

/// The number that `bytes` spell when they are one to nineteen ASCII digits and nothing else, which always fits 64
/// bits: what the `FromStr` of an integer reads from them, with no decoding and no check of text, since digits are
/// neither escapes nor anything but ASCII. Eight digits at a time are read as one word, so a long identifier costs a
/// few multiplications and not one for each digit.
fn digits(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || bytes.len() > 19 {
        return None;
    }
    let (eights, rest) = bytes.as_chunks::<8>();
    let mut number = 0;
    for eight in eights {
        number = number * 100_000_000 + eight_digits(*eight)?;
    }
    for &byte in rest {
        let digit = byte.wrapping_sub(b'0');
        if digit > 9 {
            return None;
        }
        number = number * 10 + u64::from(digit);
    }
    Some(number)
}

/// The number that eight ASCII digits spell, or `None` when a byte is no digit.
const fn eight_digits(bytes: [u8; 8]) -> Option<u64> {
    let word = u64::from_le_bytes(bytes);
    // The value of each digit in its byte. A byte below `0` wraps to one with the top bit, and of the bytes above `9`
    // the addition gives the top bit to those up to `0xB9` and the subtraction leaves it to the rest. The first byte
    // that is no digit gets no borrow or carry from the digits below it, so it is always told.
    let values = word.wrapping_sub(0x3030_3030_3030_3030);
    if (values | word.wrapping_add(0x4646_4646_4646_4646)) & 0x8080_8080_8080_8080 != 0 {
        return None;
    }
    // The first digit is in the low byte. Each even byte gets the number of its two digits, at most 99, and the two
    // multiplications then weigh the four numbers, of which the low one of each lands in the high half with the other.
    let pairs = values.wrapping_mul(10).wrapping_add(values >> 8);
    let high = (pairs & 0x0000_00FF_0000_00FF).wrapping_mul((1_000_000 << 32) + 100);
    let low = (pairs >> 16 & 0x0000_00FF_0000_00FF).wrapping_mul((10_000 << 32) + 1);
    Some(high.wrapping_add(low) >> 32)
}

#[cfg(test)]
mod tests {
    use crate::form::serde::numbers::{digits, eight_digits};
    use std::format;

    #[test]
    fn eight_digits_read_as_one_word() {
        for number in [0_u64, 1, 9, 10, 12_345_678, 87_654_321, 99_999_999, 90_000_000, 9_090_909, 10_000_001] {
            let text = format!("{number:08}");
            assert_eq!(eight_digits(text.as_bytes().try_into().unwrap()), Some(number), "{text}");
            assert_eq!(digits(text.as_bytes()), Some(number), "{text}");
        }
        // Any byte that is no digit is told at every place, whatever its neighbours are.
        for at in 0..8 {
            for byte in 0..=255_u8 {
                for digit in *b"0959" {
                    let mut bytes = [digit; 8];
                    bytes[at] = byte;
                    let expected = str::from_utf8(&bytes)
                        .ok()
                        .and_then(|text| text.parse::<u64>().ok())
                        .filter(|_| byte.is_ascii_digit());
                    assert_eq!(eight_digits(bytes), expected, "{byte:#x} at {at} among {}", char::from(digit));
                }
            }
        }
        assert_eq!(digits(b"9999999999999999999"), Some(9_999_999_999_999_999_999));
        assert_eq!(digits(b"18446744073709551615"), None);
        assert_eq!(digits(b""), None);
    }
}
