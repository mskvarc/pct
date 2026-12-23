//! RFC 2231 MIME parameter values: the `name*=charset'language'value` form with RFC 2231's leniencies, and values split
//! into sections, `name*0*=…; name*1*=…`.
//!
//! RFC 8187 section 3.1 rules continuations out of HTTP, but MIME mail uses them, and RFC 7578 section 5.1.3 lists
//! RFC 2231 among the encodings `multipart/form-data` receivers see. A MIME parser needs this module; an HTTP parser
//! needs only [`rfc8187`](crate::rfc8187).
//!
//! ```
//! use pct::rfc2231::Assembler;
//!
//! let mut assembler = Assembler::new();
//! assembler.push("filename*1*", "%A4.txt")?;
//! assembler.push("filename*0*", "UTF-8'de'Gr%C3%BC%C3")?;
//! assembler.push("filename", "fallback.txt")?;
//! let param = assembler.finish().next().ok_or("no parameter")??;
//! assert_eq!(
//!     (param.attribute(), param.decode()?),
//!     ("filename", "Grüä.txt".into())
//! );
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Assembly
//!
//! - A name is `attribute [ "*" section ] [ "*" ]`, where a section is `0` or a number without leading zeros that fits
//!   a `u32` (section 7, errata 7326). Other names, such as `name*01`, are ignored rather than read as section 0, so
//!   they cannot shadow the first section.
//! - Attributes compare ASCII case-insensitively (RFC 2045 section 5.1), and the sections of an attribute may come in
//!   any order (section 3).
//! - Section 0 is required. Assembly stops at the first missing section, and the sections after it, repeated ones
//!   included, are dropped. A section repeated before that gap, `name*` together with any numbered section, or `name*`
//!   twice makes the attribute an error, since its value is ambiguous; the caller then falls back to the plain `name`.
//! - `charset'language'` comes only at the start of an extended section 0, and either part may be blank (section 4).
//!   Extended sections hold `attribute-char` and escapes; plain sections are taken as they are.
//! - The octets of all sections are joined before the charset decodes them, so a UTF-8 sequence split across sections
//!   decodes. A value whose section 0 is not extended decodes as UTF-8, which covers the MIME default US-ASCII and the
//!   raw UTF-8 of RFC 6532. A blank charset names none (section 4), so the caller chooses one with [`Param::decode_as`].
//! - [`Limits`] caps the parameters an assembler takes and the sections of one attribute.
//!
//! [`encode`] writes UTF-8 with uppercase hex and splits only between characters, so even a decoder that decodes each
//! section on its own gets the text right.

mod assembler;
mod param;
mod sections;

pub use crate::rfc2231::{
    assembler::{Assembler, LimitExceeded, Limits, Params},
    param::{Param, ParamError, ParamErrorKind},
    sections::{InvalidAttribute, InvalidAttributeKind, Section, SectionName, SectionValue, Sections, encode},
};
use crate::{
    Set,
    rfc8187::{RFC2231_ATTRIBUTE_CHAR, hash_ignoring_ascii_case},
};
use core::hash::{Hash, Hasher};

/// The characters of an attribute and of an extended section, RFC 2231 section 7 `attribute-char`: the RFC 2045
/// `token` characters except `*`, `'` and `%`, so `{` and `}` are allowed.
pub const ATTRIBUTE_CHAR: Set = RFC2231_ATTRIBUTE_CHAR;

/// Whether `attribute` is `boundary` or `charset`, ignoring ASCII case, whose plain values RFC 2231 erratum 3269 says
/// the mechanism must not alter: a parser that took their extended or continued forms would read another boundary or
/// charset than one that does not.
fn keeps_plain_value(attribute: &str) -> bool {
    ["boundary", "charset"].iter().any(|kept| attribute.eq_ignore_ascii_case(kept))
}

/// The parts of a parameter name, from [`parse_name`]. Attributes compare ignoring ASCII case (RFC 2045 section 5.1).
#[derive(Clone, Copy, Debug)]
pub struct ParamName<'a> {
    /// The attribute, as written.
    attribute: &'a str,
    /// The section number, for a section of a continued value.
    section: Option<u32>,
    /// Whether the name ends in `*`, so that the value is extended.
    extended: bool,
}

impl<'a> ParamName<'a> {
    /// The attribute, as written.
    #[must_use]
    pub const fn attribute(&self) -> &'a str {
        self.attribute
    }

    /// The section number, for a section of a continued value.
    #[must_use]
    pub const fn section(&self) -> Option<u32> {
        self.section
    }

    /// Whether the name ends in `*`, so that the value is extended: it may hold escapes, and in section 0 it starts
    /// with `charset'language'`.
    #[must_use]
    pub const fn is_extended(&self) -> bool {
        self.extended
    }
}

// Attributes compare ignoring ASCII case, so a derive, which compares the spelling, would be wrong.
impl PartialEq for ParamName<'_> {
    fn eq(&self, other: &ParamName<'_>) -> bool {
        self.attribute.eq_ignore_ascii_case(other.attribute) && self.section == other.section && self.extended == other.extended
    }
}

impl Eq for ParamName<'_> {}

// Hashes the attribute in lower case, so that names equal ignoring case hash equally.
impl Hash for ParamName<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        hash_ignoring_ascii_case(self.attribute, state);
        self.section.hash(state);
        self.extended.hash(state);
    }
}

/// The parts of the parameter name `name`, or `None` when `name` is no RFC 2231 section 7 name.
///
/// ```
/// use pct::rfc2231::parse_name;
///
/// let name = parse_name("title*1*").ok_or("not a name")?;
/// assert_eq!(
///     (name.attribute(), name.section(), name.is_extended()),
///     ("title", Some(1), true)
/// );
/// assert_eq!(
///     parse_name("title").map(|name| name.is_extended()),
///     Some(false)
/// );
/// assert_eq!(parse_name("title*01"), None);
/// assert_eq!(parse_name("title*4294967296"), None);
/// # Ok::<(), &str>(())
/// ```
#[must_use]
pub fn parse_name(name: &str) -> Option<ParamName<'_>> {
    let (rest, extended) = match name.strip_suffix('*') {
        Some(rest) => (rest, true),
        None => (name, false),
    };
    let (attribute, section) = match rest.split_once('*') {
        Some((attribute, digits)) => (attribute, Some(section_number(digits)?)),
        None => (rest, None),
    };
    let valid = !attribute.is_empty() && attribute.bytes().all(|byte| ATTRIBUTE_CHAR.contains(byte));
    valid.then_some(ParamName { attribute, section, extended })
}

/// The section number `digits` spells: `0`, or digits without a leading zero that fit a `u32`.
fn section_number(digits: &str) -> Option<u32> {
    match digits.as_bytes() {
        [b'0'] => Some(0),
        [b'1'..=b'9', rest @ ..] if rest.iter().all(u8::is_ascii_digit) => digits.parse().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
