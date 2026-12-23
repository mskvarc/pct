//! RFC 3986 (URI generic syntax): the character classes of its components, dot-segment detection, and percent-encoding
//! normalization of strings that were never validated.
//!
//! Every class is a transcription of the collected ABNF of RFC 3986 appendix A and never changes. A class lists what
//! may appear unescaped; `%` is the start of `pct-encoded` and is never a member.
//!
//! ```
//! use pct::{Pct, rfc3986};
//!
//! assert_eq!(
//!     rfc3986::SEGMENT.encoder().encode("a/b c").to_string(),
//!     "a%2Fb%20c"
//! );
//! assert!(Pct::new_in("a%2Fb", &rfc3986::SEGMENT).is_ok());
//! assert!(Pct::new_in("a/b", &rfc3986::SEGMENT).is_err());
//! assert_eq!(
//!     rfc3986::normalize_lenient("%7euser/%2f%").as_str(),
//!     "~user/%2F%25"
//! );
//! ```

mod chunks;

use crate::Set;
#[cfg(feature = "alloc")]
pub use crate::rfc3986::chunks::normalize_lenient;
pub use crate::rfc3986::chunks::{Chunk, Chunks};

/// `unreserved = ALPHA / DIGIT / "-" / "." / "_" / "~"` (section 2.3).
pub const UNRESERVED: Set = Set::EMPTY
    .add_range(b'A', b'Z')
    .add_range(b'a', b'z')
    .add_range(b'0', b'9')
    .add(b'-')
    .add(b'.')
    .add(b'_')
    .add(b'~');

/// `sub-delims = "!" / "$" / "&" / "'" / "(" / ")" / "*" / "+" / "," / ";" / "="` (section 2.2).
pub const SUB_DELIMS: Set = Set::from_ascii(b"!$&'()*+,;=");

/// `gen-delims = ":" / "/" / "?" / "#" / "[" / "]" / "@"` (section 2.2).
pub const GEN_DELIMS: Set = Set::from_ascii(b":/?#[]@");

/// `reserved = gen-delims / sub-delims` (section 2.2).
pub const RESERVED: Set = GEN_DELIMS.union(SUB_DELIMS);

/// `pchar = unreserved / pct-encoded / sub-delims / ":" / "@"` (section 3.3), without its escapes.
pub const PCHAR: Set = UNRESERVED.union(SUB_DELIMS).add(b':').add(b'@');

/// `segment = *pchar` (section 3.3): one path segment, so `/` is escaped.
pub const SEGMENT: Set = PCHAR;

/// `segment-nz-nc` (section 3.3): the first segment of a relative-path reference, where a `:` would read as a scheme.
pub const SEGMENT_NZ_NC: Set = PCHAR.remove(b':');

/// A whole path: `pchar` and `/` (section 3.3).
pub const PATH: Set = PCHAR.add(b'/');

/// `query = *( pchar / "/" / "?" )` (section 3.4).
pub const QUERY: Set = PCHAR.add(b'/').add(b'?');

/// `fragment = *( pchar / "/" / "?" )` (section 3.5).
pub const FRAGMENT: Set = QUERY;

/// `userinfo = *( unreserved / pct-encoded / sub-delims / ":" )` (section 3.2.1).
pub const USERINFO: Set = UNRESERVED.union(SUB_DELIMS).add(b':');

/// `reg-name = *( unreserved / pct-encoded / sub-delims )` (section 3.2.2).
pub const REG_NAME: Set = UNRESERVED.union(SUB_DELIMS);

/// Which dot-segment a path segment is (section 3.3), for the removal of section 5.2.4.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DotSegment {
    /// `.`, which names the current hierarchy level.
    Current,
    /// `..`, which names the parent level.
    Parent,
}

/// Which dot-segment `segment` is, counting `%2E` and `%2e` as a dot.
///
/// A dot is `unreserved`, so normalization (section 6.2.2.2) turns `%2E` into `.`; a segment such as `%2e%2E` is
/// therefore `..` and must be removed like it.
///
/// ```
/// use pct::rfc3986::{DotSegment, dot_segment};
///
/// assert_eq!(dot_segment(".."), Some(DotSegment::Parent));
/// assert_eq!(dot_segment(".%2e"), Some(DotSegment::Parent));
/// assert_eq!(dot_segment("%2E"), Some(DotSegment::Current));
/// assert_eq!(dot_segment("..."), None);
/// assert_eq!(dot_segment("%2F"), None);
/// ```
#[must_use]
pub const fn dot_segment(segment: &str) -> Option<DotSegment> {
    let mut dots: u8 = 0;
    let mut rest = segment.as_bytes();
    loop {
        rest = match rest {
            [] => {
                return match dots {
                    1 => Some(DotSegment::Current),
                    2 => Some(DotSegment::Parent),
                    0 | 3.. => None,
                };
            }
            [b'.', tail @ ..] | [b'%', b'2', b'e' | b'E', tail @ ..] => tail,
            [_, ..] => return None,
        };
        dots = dots.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        Set,
        rfc3986::{FRAGMENT, GEN_DELIMS, PATH, PCHAR, QUERY, REG_NAME, RESERVED, SEGMENT, SEGMENT_NZ_NC, SUB_DELIMS, UNRESERVED, USERINFO},
    };

    /// The members of `set` among the 128 ASCII bytes, as text.
    fn members(set: Set) -> String {
        (0..128u8).filter(|&byte| set.contains(byte)).map(char::from).collect()
    }

    #[test]
    fn classes_match_the_collected_abnf() {
        const ALNUM: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
        let with = |punctuation: &str| {
            let mut all: Vec<char> = format!("{ALNUM}{punctuation}").chars().collect();
            all.sort_unstable();
            all.into_iter().collect::<String>()
        };
        assert_eq!(members(UNRESERVED), with("-._~"));
        assert_eq!(members(PCHAR), with("!$&'()*+,-.:;=@_~"));
        assert_eq!(members(SEGMENT_NZ_NC), with("!$&'()*+,-.;=@_~"));
        assert_eq!(members(PATH), with("!$&'()*+,-./:;=@_~"));
        assert_eq!(members(QUERY), with("!$&'()*+,-./:;=?@_~"));
        assert_eq!(members(FRAGMENT), members(QUERY));
        assert_eq!(members(USERINFO), with("!$&'()*+,-.:;=_~"));
        assert_eq!(members(REG_NAME), with("!$&'()*+,-.;=_~"));
        assert_eq!(members(SEGMENT), members(PCHAR));
        assert_eq!(members(GEN_DELIMS), "#/:?@[]");
        assert_eq!(members(SUB_DELIMS), "!$&'()*+,;=");
        assert_eq!(members(RESERVED), "!#$&'()*+,/:;=?@[]");
    }
}
