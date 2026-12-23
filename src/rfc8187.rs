//! RFC 8187 extended parameter values: `charset'language'value-chars`, as in `filename*=UTF-8''na%C3%AFve.txt`.
//!
//! The module works on the value of one parameter. Splitting a header field into parameters is the header parser's job;
//! RFC 8187 section 4 says there is no generic HTTP parameter grammar.
//!
//! ```
//! use pct::rfc8187::{self, ExtValue};
//!
//! let value = ExtValue::try_from("UTF-8'de'n%c3%a4chstes%20Kapitel")?;
//! assert_eq!(value.charset().as_str(), "UTF-8");
//! assert_eq!(value.language_raw(), Some("de"));
//! assert_eq!(value.decode()?, "nächstes Kapitel");
//!
//! assert_eq!(
//!     rfc8187::encode("€ rates", None).to_string(),
//!     "UTF-8''%E2%82%AC%20rates"
//! );
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Parsing
//!
//! [`ExtValue::parse`] is strict RFC 8187 section 3.2.1. The value is split at the first two `'`, so a third `'` is an
//! error, since `'` is no `attr-char`. The charset is a non-empty run of `mime-charsetc`, which takes `%`, `{` and `}`,
//! and is compared ASCII case-insensitively, with the spelling kept. The language is a well-formed RFC 5646 tag, a
//! [`Language`]. The value is checked against [`http::ATTR_CHAR`] by the same validator as
//! [`Pct::new_in`](crate::Pct::new_in), so a raw space, `"`, `;`, `,`, `=`, `'`, non-ASCII, and `%` that starts no
//! escape are errors. Hex digits of either case are accepted (section 3.2.3). Every error carries its byte offset in
//! the whole value. [`ParseOptions`] accepts the forms that RFC 2231 and browsers let through, one leniency at a time;
//! none of them passes a malformed escape.
//!
//! # Decoding
//!
//! UTF-8 is decoded strictly: no overlong form, no surrogate, nothing past U+10FFFF (RFC 3629 sections 3 and 10).
//! ISO-8859-1 is true Latin-1, each octet the code point of the same value, and not the windows-1252 that WHATWG
//! labels `iso-8859-1`, so `iso-8859-1''%80` is U+0080 rather than `€`. US-ASCII refuses octets from 0x80. Other
//! charsets are refused, and with the `encoding_rs` feature [`ExtValue::decode_any_charset`] tries them.
//!
//! Section 3.2.1 lets a recipient ignore a value that does not decode, strip the invalid octets, or replace them.
//! [`ExtValue::decode`] reports the error, [`ExtValue::decode_lossy`] replaces, and stripping takes three lines:
//!
//! ```
//! let value = pct::rfc8187::ExtValue::try_from("UTF-8''a%FFb")?;
//! let stripped: String = value
//!     .octets()
//!     .utf8_chunks()
//!     .map(|chunk| chunk.valid())
//!     .collect();
//! assert_eq!(stripped, "ab");
//! # Ok::<(), pct::rfc8187::ParseError>(())
//! ```
//!
//! # Choosing between `name` and `name*`
//!
//! [`prefer`] applies RFC 8187 section 4.2, RFC 6266 section 4.3 and RFC 8288 section 3.4.2: the extended value wins
//! when it parses and decodes. The other rules need the whole header field and stay with its parser: a bad `name*` must
//! not fail the whole field, a repeated `title*` keeps the first (RFC 8288 section 3.4.1), and `username` with
//! `username*` is an error (RFC 7616 section 3.4).
//!
//! Which parameters have an extended form is up to each header field (section 4), such as `filename` of
//! `Content-Disposition` and `title` of `Link`. The parameters of a media type have none, so `boundary*` and `charset*`
//! in `Content-Type` are other parameters, and a parser that let them replace `boundary` or `charset` would read another
//! boundary or charset than one that does not, which RFC 2231 erratum 3269 rules out for MIME. Call [`prefer`] only
//! for a parameter whose field defines its extended form.
//!
//! # Security
//!
//! The encoder writes only `attr-char` and `%HH`, so CR, LF, `"`, `;` and `,` never reach the header. A fallback
//! `filename="…"` is a quoted-string, which this module does not write; it needs CR and LF removed. RFC 7578 section 4.2
//! rules out `filename*` in `multipart/form-data`; [`whatwg::MULTIPART_NAME`](crate::whatwg::MULTIPART_NAME) encodes
//! a filename there.

mod charset;
mod decode_error;
mod encoded_value;
mod ext_value;
mod language;
mod parse_error;
mod parse_options;

#[cfg(feature = "encoding_rs")]
pub(crate) use crate::rfc8187::charset::decode_with_encoding_rs;
pub use crate::rfc8187::{
    charset::{Charset, KnownCharset},
    decode_error::{DecodeError, DecodeErrorKind},
    encoded_value::EncodedValue,
    ext_value::ExtValue,
    language::{InvalidLanguage, Language},
    parse_error::{ParseError, ParseErrorKind},
    parse_options::ParseOptions,
};
pub(crate) use crate::rfc8187::{
    charset::{decode_known, decode_known_lossy},
    language::{eq_languages, hash_language},
};
use crate::{Encoder, Set, http};
use alloc::borrow::Cow;
use core::hash::Hasher;

/// The RFC 2231 `attribute-char`, the RFC 2045 `token` characters except `*`, `'` and `%`: [`http::ATTR_CHAR`] with `{`
/// and `}`.
pub(crate) const RFC2231_ATTRIBUTE_CHAR: Set = http::ATTR_CHAR.add(b'{').add(b'}');

/// The encoder of a value: [`http::ATTR_CHAR`] stays, everything else is escaped in uppercase hex.
pub const VALUE: Encoder = http::ATTR_CHAR.encoder();

/// Encodes `value` as an extended value in UTF-8, the only charset section 3.2.1 lets a producer use, with the
/// language `language`.
///
/// ```
/// use pct::rfc8187::{Language, encode};
///
/// let de = Language::new("de")?;
/// assert_eq!(
///     encode("Grüße", Some(de)).to_string(),
///     "UTF-8'de'Gr%C3%BC%C3%9Fe"
/// );
/// # Ok::<(), pct::rfc8187::InvalidLanguage>(())
/// ```
#[must_use]
pub const fn encode<'a>(value: &'a str, language: Option<Language<'a>>) -> EncodedValue<'a> {
    EncodedValue::new(value, language)
}

/// The value of a parameter given as plain `name` and extended `name*`: the decoded extended value when it parses
/// strictly and decodes, the plain value otherwise.
///
/// It is for a parameter whose header field defines an extended form, such as `filename` or `title`. It must not be
/// given `boundary*` or `charset*` of a media type, which has none: see [Choosing between `name` and
/// `name*`](crate::rfc8187#choosing-between-name-and-name).
///
/// ```
/// use pct::rfc8187::prefer;
///
/// assert_eq!(
///     prefer(Some("EURO rates"), Some("UTF-8''%e2%82%ac%20rates")).as_deref(),
///     Some("€ rates")
/// );
/// assert_eq!(
///     prefer(Some("fallback"), Some("UTF-8''%zz")).as_deref(),
///     Some("fallback")
/// );
/// assert_eq!(prefer(None, Some("x-unknown''abc")), None);
/// ```
#[must_use]
pub fn prefer<'a>(plain: Option<&'a str>, ext: Option<&'a str>) -> Option<Cow<'a, str>> {
    ext.and_then(|ext| ExtValue::try_from(ext).ok())
        .and_then(|value| {
            let (charset, _, octets) = value.into_parts();
            decode_known(charset.known(), octets.decode()).ok()
        })
        .or_else(|| plain.map(Cow::Borrowed))
}

/// Hashes `text` with its ASCII letters in lower case, and a terminator, so that texts equal ignoring ASCII case hash
/// equally and a hash of several texts keeps them apart: the hash of charsets, languages and RFC 2231 attributes.
pub(crate) fn hash_ignoring_ascii_case<H: Hasher>(text: &str, state: &mut H) {
    for byte in text.bytes() {
        state.write_u8(byte.to_ascii_lowercase());
    }
    // UTF-8 never holds 0xFF, so no text hashes like a prefix of another, as with `str`.
    state.write_u8(0xFF);
}

#[cfg(test)]
mod tests;
