//! RFC 8141 (URNs): the classes of the URN components, their encoders, and the percent-encoding normal form.
//!
//! RFC 8141 section 2 takes `pchar` from RFC 3986, so every class here equals an [`rfc3986`] class under the name of
//! the URN component. The encoders write upper-case hex, escape `%` and every byte of a non-ASCII character, and keep
//! every other character of `pchar`. `/` and `?` depend on the component, because a `?` followed by `+` or `=` starts
//! the next component and a `/` separates the levels of a hierarchical NSS (section 2.2).
//!
//! Section 3.1 compares the escapes of a URN without decoding them, so the normal form only writes their hex digits in
//! upper case: `urn:example:a~b` and `urn:example:a%7Eb` are different URNs. [`NORMALIZER`] is that rule for the escapes
//! of one component and no more: the same section also lowers the case of `urn` and of the NID, and ignores the r-, q-
//! and f-components, which takes the whole URN and stays with a URN parser. A URN namespace may define rules of its
//! own, which these functions do not know.
//!
//! The sets are classes of characters, not the grammar: `NSS = pchar *( pchar / "/" )` also asks for one character
//! before the first `/`, so an empty NSS or one that starts with `/` passes [`NSS`] and is still no NSS, and an r- or
//! q-component that starts with `/` or `?` passes its set likewise. The encoders write output that meets the grammar,
//! except that empty text stays empty: an f-component may be empty, but an NSS, an r-component and a q-component hold
//! at least one character, so an empty r- or q-component is left out with its `?+` or `?=`, and a URN needs a non-empty
//! NSS.
//!
//! ```
//! use pct::{Pct, rfc8141};
//!
//! assert_eq!(rfc8141::encode_nss("a/b c").to_string(), "a%2Fb%20c");
//! assert_eq!(
//!     rfc8141::encode_r_component("/x?=y").to_string(),
//!     "%2Fx%3F=y"
//! );
//! let nss = Pct::new_in("a%7eb", &rfc8141::NSS)?;
//! assert_eq!(nss.normalize_with(&rfc8141::NORMALIZER).as_str(), "a%7Eb");
//! # Ok::<(), pct::Error>(())
//! ```

use crate::{
    BufferTooSmall,
    Encoder,
    Normalizer,
    Set,
    encoder::{Composite, Output},
    hex,
    rfc3986,
    scan::find_percent,
};
#[cfg(feature = "alloc")]
use alloc::{borrow::Cow, string::String};
use core::fmt;
use memchr::memchr_iter;

/// The characters of `NSS = pchar *( pchar / "/" )` (section 2), without its escapes: [`rfc3986::PATH`]. A string of
/// them is an NSS only when it starts with a character other than `/`.
pub const NSS: Set = rfc3986::PATH;

/// The characters of `r-component = pchar *( pchar / "/" / "?" )` (section 2), without its escapes:
/// [`rfc3986::QUERY`]. A string of them is an r-component only when it starts with a character other than `/` and `?`.
pub const R_COMPONENT: Set = rfc3986::QUERY;

/// The characters of `q-component = pchar *( pchar / "/" / "?" )` (section 2), without its escapes:
/// [`rfc3986::QUERY`]. A string of them is a q-component only when it starts with a character other than `/` and `?`.
pub const Q_COMPONENT: Set = rfc3986::QUERY;

/// `f-component = fragment` (section 2), without its escapes: [`rfc3986::FRAGMENT`].
pub const F_COMPONENT: Set = rfc3986::FRAGMENT;

/// The percent-encoding normal form of section 3.1: no escape is decoded, and every escape gets upper-case hex digits.
/// It covers the escapes of a component, not the case of `urn` and of the NID, which section 3.1 lowers too.
///
/// ```
/// use pct::{Pct, rfc8141::NORMALIZER};
///
/// assert_eq!(
///     Pct::new("a%7eb%41")?.normalize_with(&NORMALIZER).as_str(),
///     "a%7Eb%41"
/// );
/// assert!(Pct::new("a%2fb")?.eq_normalized_with(Pct::new("a%2Fb")?, &NORMALIZER));
/// assert!(!Pct::new("a%7Eb")?.eq_normalized_with(Pct::new("a~b")?, &NORMALIZER));
/// # Ok::<(), pct::Error>(())
/// ```
pub const NORMALIZER: Normalizer = Normalizer::RFC3986.with_decode_set(Set::EMPTY);

/// The encoder of the NSS, whose `/` and `?` are both escaped.
const PCHAR: Encoder = rfc3986::PCHAR.encoder();

/// The encoder of the r-, q- and f-components, which keep `/` and `?`.
const QUERY: Encoder = rfc3986::QUERY.encoder();

/// The encoder of one key or value of a q-component, which also escapes `&`, `=` and `+`.
const Q_PARAM: Encoder = rfc3986::QUERY.remove(b'&').remove(b'=').remove(b'+').encoder();

/// The component an [`EncodedComponent`] is written for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Component {
    /// The NSS.
    Nss,
    /// The r-component.
    R,
    /// The q-component.
    Q,
    /// One key or value of a q-component.
    QParam,
    /// The f-component.
    F,
}

/// Encodes `text` as an NSS: `/` and `?` are escaped too, so encode each level of a hierarchical name and join them
/// with `/`.
///
/// ```
/// assert_eq!(pct::rfc8141::encode_nss("a/b?c").to_string(), "a%2Fb%3Fc");
/// assert_eq!(
///     pct::rfc8141::encode_nss("a~b&c é").to_string(),
///     "a~b&c%20%C3%A9"
/// );
/// ```
#[must_use]
pub const fn encode_nss(text: &str) -> EncodedComponent<'_> {
    EncodedComponent::new(text, Component::Nss)
}

/// Encodes `text` as an r-component: `/` and `?` stay, except as the first character and a `?` followed by `=`, which
/// would start a q-component.
///
/// ```
/// assert_eq!(
///     pct::rfc8141::encode_r_component("/x?=y?z").to_string(),
///     "%2Fx%3F=y?z"
/// );
/// ```
#[must_use]
pub const fn encode_r_component(text: &str) -> EncodedComponent<'_> {
    EncodedComponent::new(text, Component::R)
}

/// Encodes `text` as a q-component: `/` and `?` stay, except as the first character.
///
/// ```
/// assert_eq!(
///     pct::rfc8141::encode_q_component("?a/b?=c").to_string(),
///     "%3Fa/b?=c"
/// );
/// ```
#[must_use]
pub const fn encode_q_component(text: &str) -> EncodedComponent<'_> {
    EncodedComponent::new(text, Component::Q)
}

/// Encodes `text` as one key or value of a q-component made of `key=value` pairs joined by `&`: as
/// [`encode_q_component`], with `&`, `=` and `+` escaped too. RFC 8141 section 2.3.2 gives the q-component the syntax
/// of a URI query, where `&` and `=` delimit the pairs and `+` may read as a space.
///
/// ```
/// assert_eq!(
///     pct::rfc8141::encode_q_param("a&b=c+d").to_string(),
///     "a%26b%3Dc%2Bd"
/// );
/// ```
#[must_use]
pub const fn encode_q_param(text: &str) -> EncodedComponent<'_> {
    EncodedComponent::new(text, Component::QParam)
}

/// Encodes `text` as an f-component: `/` and `?` stay.
///
/// ```
/// assert_eq!(
///     pct::rfc8141::encode_f_component("a/b?c#d").to_string(),
///     "a/b?c%23d"
/// );
/// ```
#[must_use]
pub const fn encode_f_component(text: &str) -> EncodedComponent<'_> {
    EncodedComponent::new(text, Component::F)
}

/// Text encoded as one URN component, from [`encode_nss`] and its siblings, produced lazily.
///
/// ```
/// use std::borrow::Cow;
///
/// let encoded = pct::rfc8141::encode_r_component("?x y");
/// assert_eq!(encoded.to_string(), "%3Fx%20y");
/// assert_eq!(encoded.encoded_len(), 8);
/// assert!(matches!(
///     pct::rfc8141::encode_nss("abc").into_cow(),
///     Cow::Borrowed("abc")
/// ));
/// ```
#[derive(Clone, Copy, Debug)]
pub struct EncodedComponent<'a> {
    /// What is encoded.
    text: &'a str,
    /// The component whose rules apply.
    component: Component,
}

impl<'a> EncodedComponent<'a> {
    /// The encoding of `text` as `component`.
    const fn new(text: &'a str, component: Component) -> EncodedComponent<'a> {
        EncodedComponent { text, component }
    }

    /// The encoder for every byte that the component's rules leave to it.
    const fn encoder(&self) -> Encoder {
        match self.component {
            Component::Nss => PCHAR,
            Component::R | Component::Q | Component::F => QUERY,
            Component::QParam => Q_PARAM,
        }
    }

    /// The position of the first `/` or `?` from `from` that the encoder keeps and the component's rules escape.
    fn next_escape(&self, from: usize) -> Option<usize> {
        let bytes = self.text.as_bytes();
        let first = match self.component {
            Component::R | Component::Q | Component::QParam => from == 0 && matches!(bytes.first(), Some(b'/' | b'?')),
            Component::Nss | Component::F => false,
        };
        if first {
            return Some(0);
        }
        match self.component {
            Component::R => memchr_iter(b'?', bytes.get(from..)?)
                .map(|at| from + at)
                .find(|&at| bytes.get(at + 1) == Some(&b'=')),
            Component::Nss | Component::Q | Component::QParam | Component::F => None,
        }
    }

    /// The whole output as one string, borrowing the input when nothing needed escaping.
    ///
    /// ```
    /// use std::borrow::Cow;
    ///
    /// assert!(matches!(
    ///     pct::rfc8141::encode_f_component("a/b?c").into_cow(),
    ///     Cow::Borrowed("a/b?c")
    /// ));
    /// assert_eq!(pct::rfc8141::encode_q_component("/a").into_cow(), "%2Fa");
    /// ```
    #[cfg(feature = "alloc")]
    #[must_use]
    pub fn into_cow(self) -> Cow<'a, str> {
        if self.next_escape(0).is_none() {
            return self.encoder().encode(self.text).into_cow();
        }
        let mut out = String::with_capacity(self.text.len() + self.text.len() / 2);
        // Writing to a `String` never fails.
        let _ = self.write_to(&mut out);
        Cow::Owned(out)
    }

    /// The exact length of the output in bytes, or `usize::MAX` when it would not fit a `usize`.
    ///
    /// ```
    /// assert_eq!(
    ///     pct::rfc8141::encode_nss("a/é").encoded_len(),
    ///     "a%2F%C3%A9".len()
    /// );
    /// ```
    #[must_use]
    pub fn encoded_len(&self) -> usize {
        self.output_len()
    }

    /// Writes the output into `out` and returns its length.
    /// Bytes of `out` past that length may be overwritten as well, since the escaping kernels write whole chunks.
    ///
    /// ```
    /// let mut out = [0u8; 16];
    /// let len = pct::rfc8141::encode_q_param("a=b").encode_to_slice(&mut out)?;
    /// assert_eq!(&out[..len], b"a%3Db");
    /// # Ok::<(), pct::BufferTooSmall>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`BufferTooSmall`] with the length needed when `out` is too short; what `out` then holds is unspecified.
    pub fn encode_to_slice(&self, out: &mut [u8]) -> Result<usize, BufferTooSmall> {
        self.output_to_slice(out)
    }
}

// The runs of the input go to the component's encoder, and a `/` or `?` that the encoder keeps and the component's
// rules escape is written between them.
impl Composite for EncodedComponent<'_> {
    fn write_to<O: Output>(&self, out: &mut O) -> fmt::Result {
        let encoder = self.encoder();
        let mut from = 0;
        while let Some(at) = self.next_escape(from) {
            // The byte at `at` is ASCII, so both cuts land on character boundaries.
            out.encoded(&encoder.encode(self.text.get(from..at).unwrap_or_default()))?;
            out.write_str(if self.text.as_bytes().get(at) == Some(&b'/') { "%2F" } else { "%3F" })?;
            from = at + 1;
        }
        out.encoded(&encoder.encode(self.text.get(from..).unwrap_or_default()))
    }
}

impl fmt::Display for EncodedComponent<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write_to(f)
    }
}

/// Writes the two hex digits of every escape of `text` in upper case, in place, and changes nothing else. A `%` that
/// two hex digits do not follow stays as it is, so the result is defined for any text. On a valid component it gives
/// what [`NORMALIZER`] gives.
///
/// ```
/// let mut urn = String::from("urn:example:a%2fb%7e%zz%");
/// pct::rfc8141::uppercase_escapes(&mut urn);
/// assert_eq!(urn, "urn:example:a%2Fb%7E%zz%");
/// ```
pub fn uppercase_escapes(text: &mut str) {
    let mut from = 0;
    while let Some(found) = find_percent(text.as_bytes().get(from..).unwrap_or_default()) {
        let at = from + found;
        if hex::escape_at(text.as_bytes(), at).is_none() {
            from = at + 1;
            continue;
        }
        // Both digits are ASCII, so the range starts and ends on character boundaries.
        if let Some(digits) = text.get_mut(at + 1..at + 3) {
            digits.make_ascii_uppercase();
        }
        from = at + 3;
    }
}

#[cfg(test)]
#[cfg(feature = "alloc")]
mod tests {
    use crate::{
        BufferTooSmall,
        Pct,
        rfc8141::{EncodedComponent, NORMALIZER, encode_f_component, encode_nss, encode_q_component, encode_q_param, encode_r_component, uppercase_escapes},
    };
    use std::{
        borrow::Cow,
        collections::hash_map::DefaultHasher,
        hash::Hasher,
        string::{String, ToString},
    };

    #[test]
    fn encoders_follow_the_rules_of_each_component() {
        assert_eq!(encode_nss("a/b?c").to_string(), "a%2Fb%3Fc");
        assert_eq!(encode_nss("a~b&c").to_string(), "a~b&c");
        assert_eq!(encode_nss("é").to_string(), "%C3%A9");
        assert_eq!(encode_nss("%").to_string(), "%25");
        assert_eq!(encode_r_component("/x?=y").to_string(), "%2Fx%3F=y");
        assert_eq!(encode_r_component("??=").to_string(), "%3F%3F=");
        assert_eq!(encode_q_component("?a/b").to_string(), "%3Fa/b");
        assert_eq!(encode_f_component("a/b?c").to_string(), "a/b?c");
        assert_eq!(encode_q_param("a&b=c+d").to_string(), "a%26b%3Dc%2Bd");
        assert_eq!(encode_q_param("/a?b").to_string(), "%2Fa?b");
    }

    #[test]
    fn empty_input_gives_empty_output() {
        for encoder in [encode_nss, encode_r_component, encode_q_component, encode_q_param, encode_f_component] {
            assert_eq!(encoder("").to_string(), "");
            assert_eq!(encoder("").encoded_len(), 0);
            assert!(matches!(encoder("").into_cow(), Cow::Borrowed("")));
        }
    }

    #[test]
    fn into_cow_borrows_only_unchanged_input() {
        assert!(matches!(encode_nss("abc").into_cow(), Cow::Borrowed("abc")));
        assert!(matches!(encode_r_component("a/b?c").into_cow(), Cow::Borrowed("a/b?c")));
        assert!(matches!(encode_r_component("/a").into_cow(), Cow::Owned(s) if s == "%2Fa"));
    }

    #[test]
    fn lengths_and_slices_agree_with_the_display() {
        let inputs = ["", "abc", "/a b", "?=x?=y/", "é/€?", "%%%", "a&b=c+d"];
        let encoders: [fn(&str) -> EncodedComponent<'_>; 5] = [encode_nss, encode_r_component, encode_q_component, encode_q_param, encode_f_component];
        for input in inputs {
            for encoder in encoders {
                let encoded = encoder(input);
                let out = encoded.to_string();
                assert_eq!(encoded.encoded_len(), out.len(), "{input:?}");
                assert_eq!(encoded.into_cow(), out, "{input:?}");
                let mut buf = [0u8; 64];
                assert_eq!(encoded.encode_to_slice(&mut buf), Ok(out.len()), "{input:?}");
                assert_eq!(&buf[..out.len()], out.as_bytes());
                for short in 0..out.len() {
                    assert_eq!(
                        encoded.encode_to_slice(&mut buf[..short]),
                        Err(BufferTooSmall::new(out.len())),
                        "{input:?} into {short}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_normal_form_decodes_no_escape() {
        let normal = |text: &str| Pct::new(text).unwrap().normalize_with(&NORMALIZER).into_owned().into_string();
        assert_eq!(normal("%7e"), "%7E");
        assert_eq!(normal("%7E"), "%7E");
        assert_eq!(normal("%41"), "%41");
        assert_eq!(normal("a%c3%a9B"), "a%C3%A9B");
    }

    #[test]
    fn equivalence_compares_escapes_ignoring_hex_case() {
        let hash = |pct: &Pct| {
            let mut hasher = DefaultHasher::new();
            pct.hash_normalized_with(&NORMALIZER, &mut hasher);
            hasher.finish()
        };
        let (lower, upper) = (Pct::new("a%2fb").unwrap(), Pct::new("a%2Fb").unwrap());
        assert!(lower.eq_normalized_with(upper, &NORMALIZER));
        assert_eq!(hash(lower), hash(upper));
        assert!(!Pct::new("a%7Eb").unwrap().eq_normalized_with(Pct::new("a~b").unwrap(), &NORMALIZER));
    }

    #[test]
    fn uppercase_escapes_matches_the_normalizer_and_keeps_the_rest() {
        for text in ["", "abc", "%7e", "a%2fb%c3%a9", "%zz", "%", "a%4", "%%41", "%e9%"] {
            let mut upper = String::from(text);
            uppercase_escapes(&mut upper);
            assert_eq!(upper.len(), text.len());
            if let Ok(pct) = Pct::new(text) {
                assert_eq!(upper, pct.normalize_with(&NORMALIZER).as_str(), "{text:?}");
            }
        }
        let mut kept = String::from("a%zz%4%");
        uppercase_escapes(&mut kept);
        assert_eq!(kept, "a%zz%4%");
        let mut mixed = String::from("%%41é%e9");
        uppercase_escapes(&mut mixed);
        assert_eq!(mixed, "%%41é%E9");
    }
}
