//! A reference check of escapes for the tests, a byte at a time.

/// The position of the first `%` of `bytes` that two hex digits do not follow.
pub(crate) fn first_bad_escape(bytes: &[u8]) -> Option<usize> {
    (0..bytes.len()).find(|&at| bytes[at] == b'%' && !bytes.get(at + 1..at + 3).is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit)))
}
