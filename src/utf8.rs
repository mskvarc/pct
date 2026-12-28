//! UTF-8 sequences inside encoded text: the character at a byte offset, and the strict decoding of a run of escapes.
//!
//! RFC 3629 section 3 rules out overlong forms, surrogates and code points past U+10FFFF; `core::str::from_utf8`
//! enforces exactly that, so every function here that reads a character, or text, goes through it.

use crate::hex;
#[cfg(feature = "alloc")]
use alloc::{borrow::Cow, string::String};
use core::str;
#[cfg(feature = "alloc")]
use core::str::Utf8Error;

/// The number of bytes of the UTF-8 sequence that `lead` starts, or `None` if it starts none.
pub(crate) const fn sequence_len(lead: u8) -> Option<usize> {
    match lead {
        0x00..=0x7F => Some(1),
        0xC2..=0xDF => Some(2),
        0xE0..=0xEF => Some(3),
        0xF0..=0xF4 => Some(4),
        0x80..=0xC1 | 0xF5..=0xFF => None,
    }
}

/// The character whose UTF-8 sequence starts at `bytes[at]`.
pub(crate) fn char_at(bytes: &[u8], at: usize) -> Option<char> {
    let len = sequence_len(*bytes.get(at)?)?;
    str::from_utf8(bytes.get(at..at + len)?).ok()?.chars().next()
}

/// The character that the escapes starting at `bytes[at]` spell in UTF-8, with the number of bytes its escapes take.
/// The caller has read the first escape as `lead`, so its digits are not read again.
///
/// `None` when the octets are no strict UTF-8 sequence, or the escapes run out before it ends.
pub(crate) fn escaped_char_at(lead: u8, bytes: &[u8], at: usize) -> Option<(char, usize)> {
    let len = sequence_len(lead)?;
    let mut octets = [lead, 0, 0, 0];
    for (k, slot) in octets.iter_mut().enumerate().take(len).skip(1) {
        *slot = hex::escape_at(bytes, at + 3 * k)?;
    }
    let c = str::from_utf8(octets.get(..len)?).ok()?.chars().next()?;
    Some((c, 3 * len))
}

/// `bytes` as text, if they are UTF-8. The answer for up to 32 bytes of ASCII is found where it is asked for, in fewer
/// steps than the call takes that checks any other.
#[cfg(feature = "alloc")]
#[inline]
fn text(bytes: &[u8]) -> Result<&str, Utf8Error> {
    if short_ascii(bytes) {
        #[expect(unsafe_code, reason = "text of ASCII bytes without the UTF-8 check that ASCII never fails")]
        // SAFETY: every byte is ASCII, and every sequence of ASCII bytes is UTF-8.
        let text = unsafe { str::from_utf8_unchecked(bytes) };
        return Ok(text);
    }
    str::from_utf8(bytes)
}

/// Whether `bytes` are at most 32, all of them ASCII, from two words that overlap where there are more than three.
#[cfg(feature = "alloc")]
#[inline]
fn short_ascii(bytes: &[u8]) -> bool {
    const HIGH: u128 = u128::from_ne_bytes([0x80; 16]);
    if bytes.len() > 32 {
        return false;
    }
    let ends = if let (Some(first), Some(last)) = (bytes.first_chunk::<16>(), bytes.last_chunk::<16>()) {
        u128::from_le_bytes(*first) | u128::from_le_bytes(*last)
    } else if let (Some(first), Some(last)) = (bytes.first_chunk::<8>(), bytes.last_chunk::<8>()) {
        u128::from(u64::from_le_bytes(*first) | u64::from_le_bytes(*last))
    } else if let (Some(first), Some(last)) = (bytes.first_chunk::<4>(), bytes.last_chunk::<4>()) {
        u128::from(u32::from_le_bytes(*first) | u32::from_le_bytes(*last))
    } else {
        // Three bytes at most: the first, the last and one between them.
        let byte = |at: usize| u128::from(bytes.get(at).copied().unwrap_or_default());
        byte(0) | byte(bytes.len() / 2) | byte(bytes.len().saturating_sub(1))
    };
    ends & HIGH == 0
}

/// The octets as UTF-8 text, checked strictly, borrowed when they are borrowed.
#[cfg(feature = "alloc")]
#[inline]
pub(crate) fn cow_str(octets: Cow<'_, [u8]>) -> Result<Cow<'_, str>, Utf8Error> {
    match octets {
        Cow::Borrowed(bytes) => text(bytes).map(Cow::Borrowed),
        Cow::Owned(bytes) => String::from_utf8(bytes).map(Cow::Owned).map_err(|error| error.utf8_error()),
    }
}

/// The octets as text, each invalid UTF-8 sequence replaced by U+FFFD, borrowed when they are borrowed and valid.
///
/// Valid octets, by far the most, take the strict check alone, which reads ASCII a word at a time where the lossy
/// conversion reads it a byte at a time.
#[cfg(feature = "alloc")]
#[inline]
pub(crate) fn cow_str_lossy(octets: Cow<'_, [u8]>) -> Cow<'_, str> {
    match octets {
        Cow::Borrowed(bytes) => match text(bytes) {
            Ok(text) => Cow::Borrowed(text),
            Err(_) => String::from_utf8_lossy(bytes),
        },
        Cow::Owned(bytes) => match String::from_utf8(bytes) {
            Ok(text) => Cow::Owned(text),
            Err(error) => Cow::Owned(String::from_utf8_lossy(error.as_bytes()).into_owned()),
        },
    }
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "alloc")]
    use crate::utf8::text;
    use crate::{
        hex,
        utf8::{char_at, escaped_char_at, sequence_len},
    };

    #[cfg(feature = "alloc")]
    #[test]
    fn short_text_is_checked_at_every_byte() {
        for len in 0..40 {
            let mut bytes = std::vec![b'a'; len];
            assert_eq!(text(&bytes).map(str::len), Ok(len));
            for at in 0..len {
                bytes[at] = 0x80;
                assert_eq!(text(&bytes), str::from_utf8(&bytes), "{len} {at}");
                bytes[at] = 0x7F;
                assert_eq!(text(&bytes), str::from_utf8(&bytes), "{len} {at}");
            }
            // Every byte the same, and two that are not ASCII beside ones that are.
            for byte in [0x7F, 0x80, 0xFF] {
                bytes.fill(byte);
                assert_eq!(text(&bytes), str::from_utf8(&bytes), "{len} of {byte:#x}");
            }
            for at in 1..len {
                bytes.fill(b'a');
                bytes[at - 1..=at].fill(0xFF);
                assert_eq!(text(&bytes), str::from_utf8(&bytes), "{len} {at}");
            }
        }
    }

    #[test]
    fn characters_are_read_at_their_first_byte_only() {
        let text = "aé€😀".as_bytes();
        assert_eq!(char_at(text, 0), Some('a'));
        assert_eq!(char_at(text, 1), Some('é'));
        assert_eq!(char_at(text, 2), None);
        assert_eq!(char_at(text, 3), Some('€'));
        assert_eq!(char_at(text, 6), Some('😀'));
        assert_eq!(char_at(text, 10), None);
    }

    #[test]
    fn escaped_sequences_decode_strictly() {
        let char_at_start = |bytes: &[u8]| escaped_char_at(hex::escape_at(bytes, 0).unwrap(), bytes, 0);
        assert_eq!(char_at_start(b"%C3%A9"), Some(('é', 6)));
        assert_eq!(char_at_start(b"%c3%a9x"), Some(('é', 6)));
        assert_eq!(char_at_start(b"%F0%9F%98%80"), Some(('😀', 12)));
        assert_eq!(char_at_start(b"%41"), Some(('A', 3)));
        // An overlong `/`, a surrogate and a truncated sequence.
        for bad in [&b"%C0%AF"[..], b"%ED%A0%80", b"%C3", b"%C3A9", b"%80"] {
            assert_eq!(char_at_start(bad), None, "{bad:?}");
        }
        assert_eq!(sequence_len(0xF5), None);
    }
}
