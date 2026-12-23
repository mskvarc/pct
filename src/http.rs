//! The HTTP character classes that header crates share: `tchar` of RFC 9110 and `attr-char` of RFC 8187.

use crate::Set;

/// ALPHA and DIGIT.
const ALPHANUMERIC: Set = Set::EMPTY.add_range(b'A', b'Z').add_range(b'a', b'z').add_range(b'0', b'9');

/// `tchar` (RFC 9110 section 5.6.2) without `%`, which is a `tchar` but never a member of a [`Set`]; [`is_token`]
/// accepts it.
pub const TCHAR: Set = ALPHANUMERIC.union(Set::from_ascii(b"!#$&'*+-.^_`|~"));

/// `attr-char` (RFC 8187 section 3.2.1): `tchar` without `*`, `'` and `%`, the characters an extended parameter value
/// holds unescaped.
pub const ATTR_CHAR: Set = ALPHANUMERIC.union(Set::from_ascii(b"!#$&+-.^_`|~"));

/// Whether `text` is a `token` (RFC 9110 section 5.6.2): one or more `tchar`.
///
/// ```
/// assert!(pct::http::is_token("attachment"));
/// assert!(pct::http::is_token("100%"));
/// assert!(!pct::http::is_token("a b") && !pct::http::is_token(""));
/// ```
#[must_use]
pub fn is_token(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte == b'%' || TCHAR.contains(byte))
}

#[cfg(test)]
mod tests {
    use crate::http::{ATTR_CHAR, TCHAR};

    #[test]
    fn attr_char_is_tchar_without_star_and_quote() {
        assert_eq!(TCHAR.remove(b'*').remove(b'\''), ATTR_CHAR);
        let punctuation: String = (0..128u8)
            .filter(|&byte| TCHAR.contains(byte) && !byte.is_ascii_alphanumeric())
            .map(char::from)
            .collect();
        assert_eq!(punctuation, "!#$&'*+-.^_`|~");
    }
}
