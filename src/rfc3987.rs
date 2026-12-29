//! RFC 3987 (IRIs): the character classes of the IRI components, the `ucschar`, `iprivate` and bidirectional
//! formatting predicates, and the mappings between IRIs and URIs.
//!
//! The ASCII part of each class equals its RFC 3986 counterpart; only the [`NonAscii`] policy differs.
//!
//! ```
//! use pct::{Pct, rfc3987};
//!
//! assert_eq!(
//!     rfc3987::IPATH.encoder().encode("/Dürst ").to_string(),
//!     "/Dürst%20"
//! );
//! assert_eq!(rfc3987::to_uri("/Dürst"), "/D%C3%BCrst");
//! assert_eq!(
//!     rfc3987::to_iri(Pct::new("/D%C3%BCrst%2F%FC")?).as_str(),
//!     "/Dürst%2F%FC"
//! );
//! # Ok::<(), pct::Error>(())
//! ```

use crate::{NonAscii, Set, rfc3986};
#[cfg(feature = "alloc")]
use crate::{Pct, Percent, pct::from_valid};
#[cfg(feature = "alloc")]
use alloc::{borrow::Cow, string::String};
#[cfg(feature = "alloc")]
use memchr::memchr_iter;

/// `iunreserved = ALPHA / DIGIT / "-" / "." / "_" / "~" / ucschar` (section 2.2).
pub const IUNRESERVED: Set = rfc3986::UNRESERVED.with_non_ascii(NonAscii::Ucschar);

/// `ipchar = iunreserved / pct-encoded / sub-delims / ":" / "@"`, without its escapes.
pub const IPCHAR: Set = rfc3986::PCHAR.with_non_ascii(NonAscii::Ucschar);

/// `isegment = *ipchar`: one path segment.
pub const ISEGMENT: Set = IPCHAR;

/// `isegment-nz-nc`: the first segment of a relative-path reference.
pub const ISEGMENT_NZ_NC: Set = rfc3986::SEGMENT_NZ_NC.with_non_ascii(NonAscii::Ucschar);

/// A whole path: `ipchar` and `/`.
pub const IPATH: Set = rfc3986::PATH.with_non_ascii(NonAscii::Ucschar);

/// `iquery = *( ipchar / iprivate / "/" / "?" )`, the one component that admits `iprivate`.
pub const IQUERY: Set = rfc3986::QUERY.with_non_ascii(NonAscii::UcscharOrPrivate);

/// `ifragment = *( ipchar / "/" / "?" )`.
pub const IFRAGMENT: Set = rfc3986::FRAGMENT.with_non_ascii(NonAscii::Ucschar);

/// `iuserinfo = *( iunreserved / pct-encoded / sub-delims / ":" )`.
pub const IUSERINFO: Set = rfc3986::USERINFO.with_non_ascii(NonAscii::Ucschar);

/// `ireg-name = *( iunreserved / pct-encoded / sub-delims )`.
pub const IREG_NAME: Set = rfc3986::REG_NAME.with_non_ascii(NonAscii::Ucschar);

/// Whether `c` is `ucschar` (section 2.2): the non-ASCII characters an IRI may hold outside the query, which exclude
/// the C1 controls, surrogates, private use and the noncharacters.
///
/// ```
/// use pct::rfc3987::is_ucschar;
///
/// assert!(is_ucschar('é') && is_ucschar('日'));
/// assert!(!is_ucschar('a') && !is_ucschar('\u{E000}') && !is_ucschar('\u{FFFE}'));
/// ```
#[must_use]
pub const fn is_ucschar(c: char) -> bool {
    let code = c as u32;
    match code {
        0xA0..=0xD7FF | 0xF900..=0xFDCF | 0xFDF0..=0xFFEF | 0xE1000..=0xEFFFD => true,
        0x1_0000..=0xD_FFFD => code & 0xFFFF <= 0xFFFD,
        _other => false,
    }
}

/// Whether `c` is `iprivate` (section 2.2): a private-use character, which only the query may hold.
///
/// ```
/// use pct::rfc3987::is_iprivate;
///
/// assert!(is_iprivate('\u{E000}') && !is_iprivate('é'));
/// ```
#[must_use]
pub const fn is_iprivate(c: char) -> bool {
    matches!(c as u32, 0xE000..=0xF8FF | 0xF_0000..=0xF_FFFD | 0x10_0000..=0x10_FFFD)
}

/// Whether `c` is one of the bidirectional formatting characters (U+200E, U+200F, U+202A to U+202E) that an IRI must
/// not contain (section 4.1).
///
/// ```
/// use pct::rfc3987::{is_bidi_format, is_ucschar};
///
/// assert!(is_bidi_format('\u{200F}') && is_ucschar('\u{200F}'));
/// assert!(!is_bidi_format('\u{200D}'));
/// ```
#[must_use]
pub const fn is_bidi_format(c: char) -> bool {
    matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}')
}

/// The URI an IRI maps to (section 3.1): every non-ASCII character escaped as its UTF-8 octets, and all ASCII, `%`
/// included, left as it is. Borrowed when `iri` is ASCII.
///
/// ```
/// assert_eq!(
///     pct::rfc3987::to_uri("/résumé?q=日本"),
///     "/r%C3%A9sum%C3%A9?q=%E6%97%A5%E6%9C%AC"
/// );
/// ```
///
/// `iri` is not checked. An IRI cannot hold a space, `<`, `>`, `"`, `{`, `}`, `|`, `\`, `^` or `` ` ``, and section
/// 3.1 says that a conversion which finds one and does not escape it should fail. Here it stays in the output, so check
/// each component of untrusted text with [`Pct::new_in`] first:
///
/// ```
/// use pct::{Pct, rfc3987};
///
/// assert_eq!(rfc3987::to_uri("/a b"), "/a b");
/// assert!(Pct::new_in("/a b", &rfc3987::IPATH).is_err());
/// ```
#[cfg(feature = "alloc")]
#[must_use]
pub fn to_uri(iri: &str) -> Cow<'_, str> {
    Set::ALL_ASCII.encoder().with_percent(Percent::Keep).encode(iri).into_cow()
}

/// The characters [`to_iri_query`] decodes: [`IUNRESERVED`] and `iprivate`.
#[cfg(feature = "alloc")]
const IUNRESERVED_OR_PRIVATE: Set = rfc3986::UNRESERVED.with_non_ascii(NonAscii::UcscharOrPrivate);

/// The characters [`to_iri_beyond_ascii`] decodes: `ucschar` alone.
#[cfg(feature = "alloc")]
const UCSCHAR: Set = Set::EMPTY.with_non_ascii(NonAscii::Ucschar);

/// The characters [`to_iri_query_beyond_ascii`] decodes: `ucschar` and `iprivate`.
#[cfg(feature = "alloc")]
const UCSCHAR_OR_PRIVATE: Set = Set::EMPTY.with_non_ascii(NonAscii::UcscharOrPrivate);

/// The IRI a URI maps to (section 3.2), outside the query.
///
/// ```
/// let uri = pct::Pct::new("/r%C3%A9sum%C3%A9%E2%80%8E%20")?;
/// assert_eq!(pct::rfc3987::to_iri(uri).as_str(), "/résumé%E2%80%8E%20");
/// # Ok::<(), pct::Error>(())
/// ```
///
/// An escape is decoded when it is an `unreserved` ASCII character, or when its run of escapes is strict UTF-8 for a
/// `ucschar`. `%25`, `reserved` characters, ASCII characters URIs forbid, octets that are not UTF-8 and the
/// bidirectional formatting characters of section 4.1 stay escaped, as written. Section 3.2 says to assume no charset
/// but UTF-8, so `%E9` stays. Borrowed when nothing is decoded.
#[cfg(feature = "alloc")]
#[must_use]
pub fn to_iri(uri: &Pct) -> Cow<'_, Pct> {
    map_to_iri(uri, &IUNRESERVED)
}

/// The IRI a URI query maps to: as [`to_iri`], with `iprivate` characters decoded too.
///
/// ```
/// let query = pct::Pct::new("q=%EE%80%80")?;
/// assert_eq!(pct::rfc3987::to_iri_query(query).as_str(), "q=\u{E000}");
/// # Ok::<(), pct::Error>(())
/// ```
#[cfg(feature = "alloc")]
#[must_use]
pub fn to_iri_query(query: &Pct) -> Cow<'_, Pct> {
    map_to_iri(query, &IUNRESERVED_OR_PRIVATE)
}

/// The IRI a URI maps to outside the query, as [`to_iri`], except that every escape of an ASCII octet stays as written.
/// Only a run of escapes that is strict UTF-8 for a `ucschar` is decoded, so `%7E` stays `%7E` where `to_iri` writes
/// `~`. This suits a URN, whose escapes RFC 8141 section 3.1 forbids decoding.
///
/// ```
/// let uri = pct::Pct::new("urn:example:a%7Eb:r%C3%A9sum%C3%A9")?;
/// assert_eq!(
///     pct::rfc3987::to_iri_beyond_ascii(uri).as_str(),
///     "urn:example:a%7Eb:résumé"
/// );
/// assert_eq!(pct::rfc3987::to_iri(uri).as_str(), "urn:example:a~b:résumé");
/// # Ok::<(), pct::Error>(())
/// ```
#[cfg(feature = "alloc")]
#[must_use]
pub fn to_iri_beyond_ascii(uri: &Pct) -> Cow<'_, Pct> {
    map_to_iri(uri, &UCSCHAR)
}

/// The IRI a URI query maps to: as [`to_iri_beyond_ascii`], with `iprivate` characters decoded too.
///
/// ```
/// let query = pct::Pct::new("q=%EE%80%80%7E")?;
/// assert_eq!(
///     pct::rfc3987::to_iri_query_beyond_ascii(query).as_str(),
///     "q=\u{E000}%7E"
/// );
/// # Ok::<(), pct::Error>(())
/// ```
#[cfg(feature = "alloc")]
#[must_use]
pub fn to_iri_query_beyond_ascii(query: &Pct) -> Cow<'_, Pct> {
    map_to_iri(query, &UCSCHAR_OR_PRIVATE)
}

/// The mapping of section 3.2: each escape, or run of escapes in strict UTF-8, of a character in `decode` is decoded,
/// and every other escape stays as written.
#[cfg(feature = "alloc")]
fn map_to_iri<'a>(uri: &'a Pct, decode: &Set) -> Cow<'a, Pct> {
    let bytes = uri.as_bytes();
    if memchr_iter(b'%', bytes).all(|at| decode.decodable_at(bytes, at).is_none()) {
        return Cow::Borrowed(uri);
    }
    let text = uri.as_str();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for at in memchr_iter(b'%', bytes) {
        if at < copied {
            continue;
        }
        if let Some((c, len)) = decode.decodable_at(bytes, at) {
            out.push_str(text.get(copied..at).unwrap_or_default());
            out.push(c);
            copied = at + len;
        }
    }
    out.push_str(text.get(copied..).unwrap_or_default());
    Cow::Owned(from_valid(out))
}

#[cfg(test)]
#[cfg(feature = "alloc")]
mod tests {
    use crate::{
        Pct,
        rfc3987::{is_bidi_format, is_iprivate, is_ucschar, to_iri, to_iri_beyond_ascii, to_iri_query, to_iri_query_beyond_ascii, to_uri},
    };
    use std::borrow::Cow;

    #[test]
    fn range_ends_of_ucschar_and_iprivate() {
        for c in [
            '\u{A0}',
            '\u{D7FF}',
            '\u{F900}',
            '\u{FDCF}',
            '\u{FDF0}',
            '\u{FFEF}',
            '\u{10000}',
            '\u{1FFFD}',
            '\u{E1000}',
            '\u{EFFFD}',
        ] {
            assert!(is_ucschar(c), "{c:?}");
        }
        for c in [
            '\u{9F}',
            '\u{E000}',
            '\u{FDD0}',
            '\u{FFF0}',
            '\u{1FFFE}',
            '\u{E0000}',
            '\u{F0000}',
            '\u{10FFFD}',
        ] {
            assert!(!is_ucschar(c), "{c:?}");
        }
        assert!(is_iprivate('\u{E000}') && is_iprivate('\u{F8FF}') && is_iprivate('\u{10FFFD}') && !is_iprivate('\u{10FFFE}'));
        assert!(is_bidi_format('\u{200E}') && is_bidi_format('\u{202E}') && !is_bidi_format('\u{202F}'));
    }

    #[test]
    fn section_3_2_1_examples_map_as_specified() {
        let iri = |uri: &str| to_iri(Pct::new(uri).unwrap()).into_owned().into_string();
        assert_eq!(iri("http://www.example.org/D%C3%BCrst"), "http://www.example.org/Dürst");
        assert_eq!(iri("http://www.example.org/D%FCrst"), "http://www.example.org/D%FCrst");
        assert_eq!(iri("http://xn--99zt52a.example.org/%e2%80%ae"), "http://xn--99zt52a.example.org/%e2%80%ae");
        assert_eq!(iri("%7e%2F%25%20%C0%AF"), "~%2F%25%20%C0%AF");
        assert!(matches!(to_iri(Pct::new("a%2Fb").unwrap()), Cow::Borrowed(_)));
    }

    #[test]
    fn private_use_is_literal_only_in_the_query() {
        let uri = Pct::new("%EE%80%80").unwrap();
        assert_eq!(to_iri(uri).as_str(), "%EE%80%80");
        assert_eq!(to_iri_query(uri).as_str(), "\u{E000}");
    }

    #[test]
    fn the_mapping_beyond_ascii_keeps_every_ascii_escape() {
        let uri = Pct::new("/r%C3%A9sum%C3%A9%E2%80%8E%20").unwrap();
        assert_eq!(to_iri_beyond_ascii(uri).as_str(), "/résumé%E2%80%8E%20");
        assert_eq!(to_iri_beyond_ascii(uri), to_iri(uri));
        let ascii = Pct::new("a%7Eb%41").unwrap();
        assert!(matches!(to_iri_beyond_ascii(ascii), Cow::Borrowed(kept) if kept.as_str() == "a%7Eb%41"));
        assert_eq!(to_iri(ascii).as_str(), "a~bA");
        let kept = Pct::new("%25%E9%EE%80%80").unwrap();
        assert_eq!(to_iri_beyond_ascii(kept).as_str(), "%25%E9%EE%80%80");
        assert_eq!(to_iri_query_beyond_ascii(Pct::new("q=%EE%80%80%7E").unwrap()).as_str(), "q=\u{E000}%7E");
    }

    #[test]
    fn iri_to_uri_escapes_only_non_ascii() {
        assert_eq!(to_uri("a b%zz/é"), "a b%zz/%C3%A9");
        assert!(matches!(to_uri("ascii"), Cow::Borrowed("ascii")));
    }
}
