//! The specification algorithms transcribed as directly as possible, with no regard for speed, as the reference the
//! fast paths are tested and fuzzed against.
//!
//! Nothing in this file calls the code it checks. The oracle reads the values it is given through their accessors (the
//! bitmap and the non-ASCII policy of a `Set`, the policies of an `Encoder` and a `Normalizer`) and decides membership
//! with its own test and its own RFC 3987 ranges. Two dependencies of the crate do part of the work, as they do for the
//! crate: `endonym` checks language tags in `ext_value` and `initial_section`, since RFC 5646 is `endonym`'s to test,
//! and `encoding_rs` supplies the charset tables of `decode_any_charset` and of the encoders the tests give
//! `form_serialize`, around which the oracle applies the documented rules itself. The module `adapters` runs the crate
//! and gives its answers in the types of the oracle.

#[cfg(feature = "rfc8187")]
pub(crate) mod adapters;
#[cfg(test)]
mod properties;

#[cfg(feature = "rfc2231")]
use crate::rfc2231::ParamErrorKind;
#[cfg(feature = "rfc8187")]
use crate::rfc8187::{DecodeErrorKind, KnownCharset};
use crate::{AsciiCase, Encoder, ErrorKind, HexCase, NonAscii, Normalizer, Percent, Set, Space};
#[cfg(feature = "rfc2231")]
use alloc::collections::BTreeMap;
use alloc::{format, string::String, vec::Vec};
#[cfg(all(feature = "encoding_rs", feature = "rfc8187"))]
use core::slice;
use core::{convert::identity, str};
#[cfg(all(feature = "encoding_rs", feature = "rfc8187"))]
use encoding_rs::{DecoderResult, Encoding, REPLACEMENT, UTF_16BE, UTF_16LE};
#[cfg(feature = "rfc8187")]
use endonym::tag::LanguageTag;

/// RFC 3987 section 2.2 `ucschar`, range by range as the ABNF lists them.
const UCSCHAR: [(u32, u32); 17] = [
    (0xA0, 0xD7FF),
    (0xF900, 0xFDCF),
    (0xFDF0, 0xFFEF),
    (0x1_0000, 0x1_FFFD),
    (0x2_0000, 0x2_FFFD),
    (0x3_0000, 0x3_FFFD),
    (0x4_0000, 0x4_FFFD),
    (0x5_0000, 0x5_FFFD),
    (0x6_0000, 0x6_FFFD),
    (0x7_0000, 0x7_FFFD),
    (0x8_0000, 0x8_FFFD),
    (0x9_0000, 0x9_FFFD),
    (0xA_0000, 0xA_FFFD),
    (0xB_0000, 0xB_FFFD),
    (0xC_0000, 0xC_FFFD),
    (0xD_0000, 0xD_FFFD),
    (0xE_1000, 0xE_FFFD),
];

/// RFC 3987 section 2.2 `iprivate`.
const IPRIVATE: [(u32, u32); 3] = [(0xE000, 0xF8FF), (0xF_0000, 0xF_FFFD), (0x10_0000, 0x10_FFFD)];

/// The bidirectional formatting characters that RFC 3987 section 4.1 rules out of an IRI: LRM, RLM, LRE, RLE, PDF, LRO
/// and RLO.
const BIDI_FORMAT: [char; 7] = ['\u{200E}', '\u{200F}', '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}'];

/// Whether `c` lies in one of `ranges`.
fn in_ranges(c: char, ranges: &[(u32, u32)]) -> bool {
    ranges.iter().any(|&(first, last)| (first..=last).contains(&u32::from(c)))
}

/// Whether `c` is RFC 3987 `ucschar`.
pub(crate) fn is_ucschar(c: char) -> bool {
    in_ranges(c, &UCSCHAR)
}

/// Whether `c` is RFC 3987 `iprivate`.
pub(crate) fn is_iprivate(c: char) -> bool {
    in_ranges(c, &IPRIVATE)
}

/// Whether `c` is one of the bidirectional formatting characters of RFC 3987 section 4.1.
pub(crate) fn is_bidi_format(c: char) -> bool {
    BIDI_FORMAT.contains(&c)
}

/// Whether `c` is a member of `set`: an ASCII character when its bit is set, any other as the [`NonAscii`] policy of
/// the set says, never a bidirectional formatting character under the RFC 3987 policies.
pub(crate) fn member(set: &Set, c: char) -> bool {
    match u8::try_from(c) {
        Ok(byte) if byte.is_ascii() => set.bits() >> byte & 1 != 0,
        Ok(_) | Err(_) => match set.non_ascii() {
            NonAscii::Escape => false,
            NonAscii::Ucschar => is_ucschar(c) && !is_bidi_format(c),
            NonAscii::UcscharOrPrivate => (is_ucschar(c) || is_iprivate(c)) && !is_bidi_format(c),
            NonAscii::Keep => true,
        },
    }
}

/// The value of the hex digit `byte`.
fn hex_value(byte: u8) -> Option<u8> {
    char::from(byte).to_digit(16).and_then(|value| u8::try_from(value).ok())
}

/// The octet of the escape at `bytes[at]`, if `bytes[at]` is `%` followed by two hex digits.
fn escape(bytes: &[u8], at: usize) -> Option<u8> {
    match bytes.get(at..at + 3)? {
        [b'%', hi, lo] => Some(hex_value(*hi)? * 16 + hex_value(*lo)?),
        _ => None,
    }
}

/// `%` and the two hex digits of `octet` in `case`.
fn escaped(octet: u8, case: HexCase) -> String {
    match case {
        HexCase::Upper => format!("%{octet:02X}"),
        HexCase::Lower => format!("%{octet:02x}"),
    }
}

/// The first fault of `text` as percent-encoded text whose literal characters are in `set`, or in any set when `set`
/// is `None`.
pub(crate) fn validate(text: &str, set: Option<&Set>) -> Result<(), (ErrorKind, usize)> {
    let bytes = text.as_bytes();
    let mut at = 0;
    while let Some(c) = text.get(at..).and_then(|rest| rest.chars().next()) {
        if c == '%' {
            escape(bytes, at).ok_or((ErrorKind::InvalidEscape, at))?;
            at += 3;
            continue;
        }
        if set.is_some_and(|set| !member(set, c)) {
            return Err((ErrorKind::Disallowed, at));
        }
        at += c.len_utf8();
    }
    Ok(())
}

/// The octets of valid percent-encoded text.
pub(crate) fn decode(text: &str) -> Vec<u8> {
    decode_lenient(text.as_bytes())
}

/// The WHATWG URL percent-decode algorithm (section 1.3).
pub(crate) fn decode_lenient(input: &[u8]) -> Vec<u8> {
    let mut output = Vec::new();
    let mut at = 0;
    while let Some(&byte) = input.get(at) {
        if let Some(octet) = escape(input, at) {
            output.push(octet);
            at += 3;
        } else {
            output.push(byte);
            at += 1;
        }
    }
    output
}

/// `text` encoded by `encoder`, one character at a time; an escape kept by [`Percent::KeepEscapes`] is copied whole.
pub(crate) fn encode(text: &str, encoder: &Encoder) -> String {
    encode_units(text.as_bytes(), encoder, Input::Text)
}

/// `octets` encoded by `encoder`: every non-ASCII octet escaped, ASCII as in [`encode`].
pub(crate) fn encode_bytes(octets: &[u8], encoder: &Encoder) -> String {
    encode_units(octets, encoder, Input::Octets)
}

/// What the units of an input to encode are.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Input {
    /// Characters of UTF-8 text.
    Text,
    /// Single octets.
    Octets,
}

/// `bytes` encoded by `encoder`, a character or an octet at a time as `input` says.
fn encode_units(bytes: &[u8], encoder: &Encoder, input: Input) -> String {
    let mut output = String::new();
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let c = match input {
            Input::Text => str::from_utf8(bytes.get(at..).unwrap_or_default()).ok().and_then(|rest| rest.chars().next()),
            Input::Octets => byte.is_ascii().then_some(char::from(byte)),
        };
        let unit = c.map_or(1, char::len_utf8);
        match c {
            Some('%') => match encoder.percent() {
                Percent::Keep => output.push('%'),
                Percent::KeepEscapes if escape(bytes, at).is_some() => {
                    output.push_str(str::from_utf8(bytes.get(at..at + 3).unwrap_or_default()).unwrap_or_default());
                    at += 3;
                    continue;
                }
                Percent::KeepEscapes | Percent::Escape => output.push_str(&escaped(b'%', encoder.hex_case())),
            },
            Some(' ') if encoder.space() == Space::Plus => output.push('+'),
            Some('+') if encoder.space() == Space::Plus => output.push_str(&escaped(b'+', encoder.hex_case())),
            Some(c) if member(encoder.set(), c) => output.push(c),
            Some(_) | None => {
                for &octet in bytes.get(at..at + unit).unwrap_or_default() {
                    output.push_str(&escaped(octet, encoder.hex_case()));
                }
            }
        }
        at += unit;
    }
    output
}

/// Valid percent-encoded `text` with each escape, or run of escapes in strict UTF-8, that spells a character `decode`
/// takes, other than a bidirectional formatting character, written as that character, and every other escape written
/// as `kept` writes it. `case` maps every character written as such.
fn decode_members(text: &str, decode: impl Fn(char) -> bool, case: impl Fn(char) -> char, kept: impl Fn(&str) -> String) -> String {
    let bytes = text.as_bytes();
    let mut output = String::new();
    let mut at = 0;
    while let Some(c) = text.get(at..).and_then(|rest| rest.chars().next()) {
        if escape(bytes, at).is_none() {
            output.push(case(c));
            at += c.len_utf8();
            continue;
        }
        let mut octets = Vec::new();
        let mut next = at;
        let decoded = loop {
            let Some(octet) = escape(bytes, next) else { break None };
            octets.push(octet);
            next += 3;
            match str::from_utf8(&octets) {
                Ok(text) => break text.chars().next(),
                Err(error) if error.error_len().is_some() => break None,
                Err(_) if octets.len() == 4 => break None,
                Err(_) => {}
            }
        };
        match decoded {
            Some(c) if decode(c) && !is_bidi_format(c) => {
                output.push(case(c));
                at = next;
            }
            Some(_) | None => {
                output.push_str(&kept(text.get(at..at + 3).unwrap_or_default()));
                at += 3;
            }
        }
    }
    output
}

/// Valid percent-encoded `text` in the normal form of `normalizer`: RFC 3986 section 6.2.2.1 and 6.2.2.2.
pub(crate) fn normalize(text: &str, normalizer: &Normalizer) -> String {
    let lower = normalizer.ascii_case() == AsciiCase::Lower;
    decode_members(
        text,
        |c| member(normalizer.decode_set(), c),
        |c| if lower { c.to_ascii_lowercase() } else { c },
        |written: &str| written.to_ascii_uppercase(),
    )
}

/// RFC 3987 section 3.2, converting the valid percent-encoded `uri` to an IRI: each escape, or run of escapes in strict
/// UTF-8, of a `ucschar`, of an `iprivate` when the text is a `query`, and of an RFC 3986 section 2.3 `unreserved`
/// ASCII character unless the mapping goes `beyond_ascii` only, is decoded. The bidirectional formatting characters of
/// section 4.1 and every other escape stay as written.
pub(crate) fn to_iri(uri: &str, query: bool, beyond_ascii: bool) -> String {
    let decodes = |c: char| match u8::try_from(c) {
        Ok(byte) if byte.is_ascii() => !beyond_ascii && (byte.is_ascii_alphanumeric() || b"-._~".contains(&byte)),
        Ok(_) | Err(_) => is_ucschar(c) || query && is_iprivate(c),
    };
    decode_members(uri, decodes, identity, |written: &str| String::from(written))
}

/// RFC 9651 section 4.2.10, parsing a Display String: its text and the length of input it takes.
pub(crate) fn parse_display_string(input: &str) -> Option<(String, usize)> {
    let bytes = input.as_bytes();
    if bytes.get(..2) != Some(b"%\"") {
        return None;
    }
    let mut byte_array = Vec::new();
    let mut at = 2;
    loop {
        let &char = bytes.get(at)?;
        if !(0x20..=0x7E).contains(&char) {
            return None;
        }
        if char == b'%' {
            let hi = *bytes.get(at + 1)?;
            let lo = *bytes.get(at + 2)?;
            if !matches!(hi, b'0'..=b'9' | b'a'..=b'f') || !matches!(lo, b'0'..=b'9' | b'a'..=b'f') {
                return None;
            }
            byte_array.push(hex_value(hi)? * 16 + hex_value(lo)?);
            at += 3;
        } else if char == b'"' {
            return String::from_utf8(byte_array).ok().map(|text| (text, at + 1));
        } else {
            byte_array.push(char);
            at += 1;
        }
    }
}

/// RFC 9651 section 4.1.11, serializing a Display String.
pub(crate) fn serialize_display_string(text: &str) -> String {
    let mut output = String::from("%\"");
    for &byte in text.as_bytes() {
        if byte == b'%' || byte == b'"' || !(0x20..=0x7E).contains(&byte) {
            output.push_str(&escaped(byte, HexCase::Lower));
        } else {
            output.push(char::from(byte));
        }
    }
    output.push('"');
    output
}

/// The WHATWG `application/x-www-form-urlencoded` parser (URL section 5.1), on bytes.
pub(crate) fn form_parse(input: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut output = Vec::new();
    for bytes in input.split(|&byte| byte == b'&') {
        if bytes.is_empty() {
            continue;
        }
        let (name, value) = match bytes.iter().position(|&byte| byte == b'=') {
            Some(at) => (bytes.get(..at).unwrap_or_default(), bytes.get(at + 1..).unwrap_or_default()),
            None => (bytes, &[][..]),
        };
        let plus = |part: &[u8]| part.iter().map(|&byte| if byte == b'+' { b' ' } else { byte }).collect::<Vec<u8>>();
        output.push((decode_lenient(&plus(name)), decode_lenient(&plus(value))));
    }
    output
}

/// Whether the WHATWG URL `application/x-www-form-urlencoded` percent-encode set (section 1.3) holds the isomorph of
/// `byte`: the C0 controls and the code points above `~` (C0 control set); space, `"`, `#`, `<` and `>` (query set);
/// `?`, `^`, `` ` ``, `{` and `}` (path set); `/`, `:`, `;`, `=`, `@`, `[` to `]` and `|` (userinfo set); `$` to `&`, `+`
/// and `,` (component set); and `!`, `'` to `)` and `~`.
fn form_escapes(byte: u8) -> bool {
    !(0x20..=0x7E).contains(&byte) || b" \"#<>?^`{}/:;=@[\\]|$%&+,!'()~".contains(&byte)
}

/// The WHATWG URL `application/x-www-form-urlencoded` serializer (section 5.2) of `pairs`, with `encode` as the encoder
/// of the output encoding: it gives the octets of a name or value, and an unmappable character as its decimal character
/// reference `&#N;`, which percent-encode after encoding (section 1.3) writes as `%26%23`, `N` and `%3B`.
pub(crate) fn form_serialize<N: AsRef<str>, V: AsRef<str>>(pairs: &[(N, V)], encode: impl Fn(&str) -> Vec<u8>) -> String {
    let percent_encode = |text: &str| {
        let mut output = String::new();
        for byte in encode(text) {
            if byte == b' ' {
                output.push('+');
            } else if form_escapes(byte) {
                output.push_str(&escaped(byte, HexCase::Upper));
            } else {
                output.push(char::from(byte));
            }
        }
        output
    };
    let mut output = String::new();
    for (name, value) in pairs {
        if !output.is_empty() {
            output.push('&');
        }
        output.push_str(&percent_encode(name.as_ref()));
        output.push('=');
        output.push_str(&percent_encode(value.as_ref()));
    }
    output
}

/// The leniencies of `rfc8187::ParseOptions`, as the oracle reads them.
#[cfg(feature = "rfc8187")]
#[derive(Clone, Copy, Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one flag for each leniency of `ParseOptions`, which a test turns on alone"
)]
pub(crate) struct Leniencies {
    /// A value in a quoted-string.
    pub(crate) quoted: bool,
    /// An empty charset.
    pub(crate) empty_charset: bool,
    /// `{` and `}` in the value, as the RFC 2231 `attribute-char` allows.
    pub(crate) attribute_chars: bool,
    /// A malformed language made only of characters the value may hold unescaped, kept as written.
    pub(crate) malformed_language: bool,
}

/// The parts of an extended value.
#[cfg(feature = "rfc8187")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExtParts {
    /// The charset as written.
    pub(crate) charset: String,
    /// The language as written, when not empty.
    pub(crate) language_raw: Option<String>,
    /// The language when it is a well-formed RFC 5646 tag.
    pub(crate) language: Option<String>,
    /// The decoded octets of the value.
    pub(crate) octets: Vec<u8>,
}

/// RFC 8187 section 3.2.1 `ext-value`, with the forms `leniencies` allows: the parts, or `None`.
#[cfg(feature = "rfc8187")]
pub(crate) fn ext_value(text: &str, leniencies: Leniencies) -> Option<ExtParts> {
    let text = match text.strip_prefix('"') {
        Some(quoted) if leniencies.quoted => quoted.strip_suffix('"')?,
        Some(_) => return None,
        None => text,
    };
    let mut parts = text.splitn(3, '\'');
    let charset = parts.next()?;
    let language = parts.next()?;
    let value = parts.next()?;
    let mime_charsetc = |c: char| c.is_ascii_alphanumeric() || "!#$%&+-^_`{}~".contains(c);
    if charset.is_empty() && !leniencies.empty_charset || !charset.chars().all(mime_charsetc) {
        return None;
    }
    let attr_char = |c: char| c.is_ascii_alphanumeric() || "!#$&+-.^_`|~".contains(c) || leniencies.attribute_chars && "{}".contains(c);
    let well_formed = !language.is_empty() && LanguageTag::try_from(language).is_ok();
    let kept_as_written = leniencies.malformed_language && language.chars().all(attr_char);
    if !language.is_empty() && !well_formed && !kept_as_written {
        return None;
    }
    let bytes = value.as_bytes();
    for (at, c) in value.char_indices() {
        let fine = if c == '%' { escape(bytes, at).is_some() } else { attr_char(c) };
        if !fine {
            return None;
        }
    }
    Some(ExtParts {
        charset: String::from(charset),
        language_raw: Some(String::from(language)).filter(|language| !language.is_empty()),
        language: well_formed.then(|| String::from(language)),
        octets: decode(value),
    })
}

/// The names and aliases of UTF-8, US-ASCII and ISO-8859-1 in the IANA Character Sets registry: the charsets the crate
/// decodes itself.
#[cfg(feature = "rfc8187")]
const KNOWN_CHARSETS: [(KnownCharset, &[&str]); 3] = [
    (KnownCharset::Utf8, &["UTF-8", "csUTF8"]),
    (
        KnownCharset::UsAscii,
        &[
            "US-ASCII",
            "iso-ir-6",
            "ANSI_X3.4-1968",
            "ANSI_X3.4-1986",
            "ISO_646.irv:1991",
            "ISO646-US",
            "us",
            "IBM367",
            "cp367",
            "csASCII",
        ],
    ),
    (
        KnownCharset::Iso8859_1,
        &[
            "ISO-8859-1",
            "ISO_8859-1",
            "ISO_8859-1:1987",
            "iso-ir-100",
            "latin1",
            "l1",
            "IBM819",
            "CP819",
            "csISOLatin1",
        ],
    ),
];

/// The charset `name` names among those the crate decodes itself, ignoring ASCII case (RFC 2978 section 2.3).
#[cfg(feature = "rfc8187")]
pub(crate) fn known_charset(name: &str) -> Option<KnownCharset> {
    KNOWN_CHARSETS
        .iter()
        .find(|(_, names)| names.iter().any(|known| known.eq_ignore_ascii_case(name)))
        .map(|&(charset, _)| charset)
}

/// `octets` decoded strictly from `charset`: UTF-8 by RFC 3629, US-ASCII refusing octets from 0x80, and ISO-8859-1
/// octet by octet as the code point of the same value. An error is its kind and the offset of the first octet that
/// does not decode, or where the valid UTF-8 ends.
#[cfg(feature = "rfc8187")]
pub(crate) fn decode_charset(charset: KnownCharset, octets: &[u8]) -> Result<String, (DecodeErrorKind, usize)> {
    match charset {
        KnownCharset::Utf8 => String::from_utf8(octets.to_vec()).map_err(|error| (DecodeErrorKind::InvalidUtf8, error.utf8_error().valid_up_to())),
        KnownCharset::UsAscii => match octets.iter().position(|&octet| octet >= 0x80) {
            Some(at) => Err((DecodeErrorKind::NonAscii, at)),
            None => Ok(octets.iter().map(|&octet| char::from(octet)).collect()),
        },
        KnownCharset::Iso8859_1 => Ok(octets.iter().map(|&octet| char::from(octet)).collect()),
    }
}

/// `octets` decoded from `charset`, each invalid UTF-8 sequence and each US-ASCII octet from 0x80 replaced by U+FFFD.
#[cfg(feature = "rfc8187")]
pub(crate) fn decode_charset_lossy(charset: KnownCharset, octets: &[u8]) -> String {
    match charset {
        KnownCharset::Utf8 => String::from_utf8_lossy(octets).into_owned(),
        KnownCharset::UsAscii => octets
            .iter()
            .map(|&octet| if octet < 0x80 { char::from(octet) } else { char::REPLACEMENT_CHARACTER })
            .collect(),
        KnownCharset::Iso8859_1 => octets.iter().map(|&octet| char::from(octet)).collect(),
    }
}

/// RFC 8187 section 4.2, RFC 6266 section 4.3 and RFC 8288 section 3.4.2 as the crate applies them: the extended value
/// when it parses strictly and decodes in a charset the crate knows, the plain value otherwise.
#[cfg(feature = "rfc8187")]
pub(crate) fn prefer(plain: Option<&str>, ext: Option<&str>) -> Option<String> {
    ext.and_then(|ext| ext_value(ext, Leniencies::default()))
        .and_then(|parts| decode_charset(known_charset(&parts.charset)?, &parts.octets).ok())
        .or_else(|| plain.map(String::from))
}

/// What one decoding gives: the text, or the kind and offset of the error.
#[cfg(feature = "rfc8187")]
pub(crate) type Decoded = Result<String, (DecodeErrorKind, usize)>;

/// What each decoding of an extended value or an RFC 2231 parameter gives.
#[cfg(feature = "rfc8187")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Decodings {
    /// `decode`: strict, in the charset of the value.
    pub(crate) strict: Decoded,
    /// `decode_lossy`: in the charset of the value, with U+FFFD for what does not decode.
    pub(crate) lossy: Decoded,
    /// `decode_as` UTF-8, US-ASCII and ISO-8859-1.
    pub(crate) known: [Decoded; 3],
    /// `decode_any_charset`.
    #[cfg(feature = "encoding_rs")]
    pub(crate) any: Decoded,
}

/// The decodings of `octets` in the charset `charset`, or in UTF-8 when an RFC 2231 parameter names none because its
/// section 0 is plain. A charset the crate does not know is unsupported, except to `decode_any_charset`.
#[cfg(feature = "rfc8187")]
pub(crate) fn decodings(charset: Option<&str>, octets: &[u8]) -> Decodings {
    let known = charset.map_or(Some(KnownCharset::Utf8), known_charset);
    let unsupported = (DecodeErrorKind::UnsupportedCharset, 0);
    Decodings {
        strict: known.ok_or(unsupported).and_then(|known| decode_charset(known, octets)),
        lossy: known.ok_or(unsupported).map(|known| decode_charset_lossy(known, octets)),
        known: [KnownCharset::Utf8, KnownCharset::UsAscii, KnownCharset::Iso8859_1].map(|known| decode_charset(known, octets)),
        #[cfg(feature = "encoding_rs")]
        any: decode_any_charset(charset.unwrap_or("UTF-8"), octets),
    }
}

/// `octets` decoded strictly from the charset `name` by the documented rules of `decode_any_charset`: the charsets the
/// crate knows as [`decode_charset`] decodes them, `ascii` as US-ASCII, `UTF-16` by RFC 2781 section 4.3, and every
/// other WHATWG label through `encoding_rs`, except the labels of its replacement encoding. Where an ISO or TIS label
/// maps to a Windows code page, the octets 0x80 to 0x9F are the C1 controls of the same value. An error is its kind and
/// the offset of the first octet that does not decode.
#[cfg(all(feature = "encoding_rs", feature = "rfc8187"))]
pub(crate) fn decode_any_charset(name: &str, octets: &[u8]) -> Result<String, (DecodeErrorKind, usize)> {
    let unsupported = Err((DecodeErrorKind::UnsupportedCharset, 0));
    if let Some(charset) = known_charset(name) {
        return decode_charset(charset, octets);
    }
    if name.eq_ignore_ascii_case("ascii") {
        return decode_charset(KnownCharset::UsAscii, octets);
    }
    if name.eq_ignore_ascii_case("UTF-16") {
        // RFC 2781 section 4.3: FE FF starts big-endian text and FF FE little-endian text, and the mark is no part of
        // the text; text without a mark is big-endian.
        return match octets {
            [0xFF, 0xFE, text @ ..] => decode_stream(UTF_16LE, text, 2, false),
            [0xFE, 0xFF, text @ ..] => decode_stream(UTF_16BE, text, 2, false),
            text => decode_stream(UTF_16BE, text, 0, false),
        };
    }
    let Some(encoding) = Encoding::for_label(name.as_bytes()) else {
        return unsupported;
    };
    if encoding == REPLACEMENT {
        return unsupported;
    }
    // A label names the code page itself when it spells the number of its `windows-N` encoding as `windows-N`, `cpN`,
    // `x-cpN` or `dos-N`.
    let number = encoding.name().strip_prefix("windows-");
    let label = name.to_ascii_lowercase();
    let code_page = number.is_some_and(|number| ["windows-", "cp", "x-cp", "dos-"].iter().any(|prefix| label == format!("{prefix}{number}")));
    decode_stream(encoding, octets, 0, number.is_some() && !code_page)
}

/// `octets`, which start at octet `offset` of the value, decoded strictly from `encoding` fed one octet at a time, the
/// octets 0x80 to 0x9F written as the C1 controls of the same value when `c1_controls`, which only single-byte code
/// pages ask for. An error is [`DecodeErrorKind::Malformed`] at the first octet of the first malformed sequence.
#[cfg(all(feature = "encoding_rs", feature = "rfc8187"))]
fn decode_stream(encoding: &'static Encoding, octets: &[u8], offset: usize, c1_controls: bool) -> Result<String, (DecodeErrorKind, usize)> {
    let mut decoder = encoding.new_decoder_without_bom_handling();
    let mut text = Vec::new();
    let mut buffer = [0u8; 64];
    let mut consumed = 0;
    let mut at = 0;
    loop {
        let (mut input, last): (&[u8], bool) = match octets.get(at) {
            Some(&octet) if c1_controls && (0x80..=0x9F).contains(&octet) => {
                text.extend_from_slice(char::from(octet).encode_utf8(&mut [0; 4]).as_bytes());
                consumed += 1;
                at += 1;
                continue;
            }
            Some(octet) => (slice::from_ref(octet), false),
            None => (&[], true),
        };
        loop {
            let (result, read, written) = decoder.decode_to_utf8_without_replacement(input, &mut buffer, last);
            text.extend_from_slice(buffer.get(..written).unwrap_or_default());
            consumed += read;
            input = input.get(read..).unwrap_or_default();
            match result {
                DecoderResult::InputEmpty => break,
                DecoderResult::OutputFull if read + written > 0 => {}
                DecoderResult::OutputFull => return Err((DecodeErrorKind::Malformed, offset + consumed)),
                DecoderResult::Malformed(bad, after) => {
                    return Err((
                        DecodeErrorKind::Malformed,
                        offset + consumed.saturating_sub(usize::from(bad) + usize::from(after)),
                    ));
                }
            }
        }
        if last {
            return Ok(String::from_utf8(text).unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()));
        }
        at += 1;
    }
}

/// RFC 2231 section 7 `attribute-char`: the RFC 2045 `token` characters, ASCII other than the controls, space and the
/// `tspecials`, except `*`, `'` and `%`.
#[cfg(feature = "rfc2231")]
fn attribute_char(c: char) -> bool {
    c.is_ascii() && !c.is_ascii_control() && !" ()<>@,;:\\\"/[]?=*'%".contains(c)
}

/// A parameter name of RFC 2231 section 7 with erratum 7326, `attribute [ "*" section ] [ "*" ]`, where a section is `0`
/// or a number without a leading zero that fits a `u32` (section 3): the attribute, the section, and whether the name
/// ends in `*`.
#[cfg(feature = "rfc2231")]
fn param_name(name: &str) -> Option<(&str, Option<u32>, bool)> {
    let (attribute, rest) = name.split_at_checked(name.find('*').unwrap_or(name.len()))?;
    if attribute.is_empty() || !attribute.chars().all(attribute_char) {
        return None;
    }
    let (section, extended) = match rest {
        "" => (None, false),
        "*" => (None, true),
        _ => {
            let digits = rest.strip_prefix('*')?;
            let (digits, extended) = digits.strip_suffix('*').map_or((digits, false), |digits| (digits, true));
            let no_leading_zero = digits == "0" || digits.starts_with(['1', '2', '3', '4', '5', '6', '7', '8', '9']);
            if !no_leading_zero || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            (Some(digits.parse().ok()?), extended)
        }
    };
    Some((attribute, section, extended))
}

/// RFC 2231 section 4 `charset'language'value`, the start of an extended section 0 or of a whole `name*`, with either
/// part blank: the charset, which RFC 2231 takes as any registered name, so with `.` and `:` beyond `mime-charsetc`; the
/// language if not blank, kept as written when it is malformed but made of `attribute-char`; and the octets.
#[cfg(feature = "rfc2231")]
fn initial_section(value: &str) -> Result<(String, Option<String>, Vec<u8>), ParamErrorKind> {
    // A `"` that starts the value is quoted-string syntax the caller did not remove, and no `attribute-char`. The crate
    // reports it before the delimiters and the charset, an order its documentation leaves open.
    if value.starts_with('"') {
        return Err(ParamErrorKind::Disallowed);
    }
    let mut parts = value.splitn(3, '\'');
    let (Some(charset), Some(language), Some(rest)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(ParamErrorKind::MissingDelimiter);
    };
    if !charset.chars().all(|c| c.is_ascii_alphanumeric() || "!#$%&+-^_`{}~.:".contains(c)) {
        return Err(ParamErrorKind::InvalidCharset);
    }
    if !language.is_empty() && LanguageTag::try_from(language).is_err() && !language.chars().all(attribute_char) {
        return Err(ParamErrorKind::Disallowed);
    }
    let language = Some(String::from(language)).filter(|language| !language.is_empty());
    Ok((String::from(charset), language, extended_section(rest)?))
}

/// The octets of an extended section, RFC 2231 section 7 `*( ext-octet / attribute-char )`.
#[cfg(feature = "rfc2231")]
fn extended_section(value: &str) -> Result<Vec<u8>, ParamErrorKind> {
    let bytes = value.as_bytes();
    for (at, c) in value.char_indices() {
        if c == '%' && escape(bytes, at).is_none() {
            return Err(ParamErrorKind::InvalidEscape);
        }
        if c != '%' && !attribute_char(c) {
            return Err(ParamErrorKind::Disallowed);
        }
    }
    Ok(decode(value))
}

/// One parameter as RFC 2231 assembles it.
#[cfg(feature = "rfc2231")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Assembled {
    /// The attribute as written in section 0 or in `name*`.
    pub(crate) attribute: String,
    /// The charset of an extended section 0, empty when blank; `None` when section 0 is plain.
    pub(crate) charset: Option<String>,
    /// The language of an extended section 0, when not blank.
    pub(crate) language: Option<String>,
    /// The octets of the sections, joined.
    pub(crate) octets: Vec<u8>,
}

/// Why the sections of an attribute do not assemble: the attribute in lower case, the section of the defect, if it is
/// in one, and the kind of the defect.
#[cfg(feature = "rfc2231")]
pub(crate) type Unassembled = (String, Option<u32>, ParamErrorKind);

/// Whether each push is taken, and each attribute assembled or why not.
#[cfg(feature = "rfc2231")]
pub(crate) type Assembly = (Vec<bool>, Vec<Result<Assembled, Unassembled>>);

/// One parameter taken for assembly: the attribute as written, the section, whether it is extended, and the value.
#[cfg(feature = "rfc2231")]
type Part<'a> = (&'a str, Option<u32>, bool, &'a str);

/// RFC 2231 sections 3, 4 and 4.1 with erratum 3269, assembling the parameters `params` of one header field, pushed in
/// order, with at most `max_params` parameters taken and `max_sections` sections per attribute, as the crate documents
/// it: whether each push is taken, and each attribute in the order of its lower-case bytes, assembled or why not.
///
/// A name without `*`, one that is no RFC 2231 name, and the names of `boundary` and `charset`, whose plain values
/// erratum 3269 keeps, are ignored and always taken. Attributes compare ignoring ASCII case. `name*` together with a
/// numbered section, or twice, is ambiguous. Otherwise section 0 must be there, the sections from it up to the first
/// gap are the value, a section repeated among them is an error, and so are more of them than `max_sections`. Then the
/// sections are read in order, and the first defect in one is the error.
#[cfg(feature = "rfc2231")]
pub(crate) fn assemble(params: &[(&str, &str)], max_params: usize, max_sections: u32) -> Assembly {
    let mut taken: Vec<Part<'_>> = Vec::new();
    let mut pushes = Vec::new();
    for &(name, value) in params {
        let part = param_name(name).filter(|&(attribute, section, extended)| {
            (section.is_some() || extended) && !["boundary", "charset"].iter().any(|kept| attribute.eq_ignore_ascii_case(kept))
        });
        match part {
            Some(_) if taken.len() >= max_params => pushes.push(false),
            Some((attribute, section, extended)) => {
                taken.push((attribute, section, extended, value));
                pushes.push(true);
            }
            None => pushes.push(true),
        }
    }
    let mut attributes: BTreeMap<String, Vec<Part<'_>>> = BTreeMap::new();
    for part in taken {
        attributes.entry(part.0.to_ascii_lowercase()).or_default().push(part);
    }
    let assembled = attributes
        .into_iter()
        .map(|(attribute, parts)| assemble_attribute(&parts, max_sections).map_err(|(section, kind)| (attribute, section, kind)))
        .collect();
    (pushes, assembled)
}

/// The parameter the parts `parts` of one attribute assemble into, or the section and kind of the defect.
#[cfg(feature = "rfc2231")]
fn assemble_attribute(parts: &[Part<'_>], max_sections: u32) -> Result<Assembled, (Option<u32>, ParamErrorKind)> {
    let whole: Vec<&Part<'_>> = parts.iter().filter(|part| part.1.is_none()).collect();
    match whole.as_slice() {
        [] => {}
        [(attribute, _, _, value)] if parts.len() == 1 => {
            let (charset, language, octets) = initial_section(value).map_err(|kind| (None, kind))?;
            return Ok(Assembled {
                attribute: String::from(*attribute),
                charset: Some(charset),
                language,
                octets,
            });
        }
        [_, ..] => return Err((None, ParamErrorKind::Ambiguous)),
    }
    let sections = |number: u32| parts.iter().filter(move |part| part.1 == Some(number));
    let mut run = 0u32;
    while sections(run).next().is_some() {
        run = run.saturating_add(1);
    }
    if run == 0 {
        return Err((None, ParamErrorKind::MissingFirstSection));
    }
    if let Some(repeated) = (0..run).find(|&number| sections(number).count() > 1) {
        return Err((Some(repeated), ParamErrorKind::RepeatedSection));
    }
    if run > max_sections {
        return Err((None, ParamErrorKind::TooManySections));
    }
    let mut assembled = Assembled {
        attribute: String::new(),
        charset: None,
        language: None,
        octets: Vec::new(),
    };
    for number in 0..run {
        let Some(&(attribute, _, extended, value)) = sections(number).next() else {
            break;
        };
        let defect = |kind| (Some(number), kind);
        match (number, extended) {
            (0, true) => {
                let (charset, language, octets) = initial_section(value).map_err(defect)?;
                assembled = Assembled {
                    attribute: String::from(attribute),
                    charset: Some(charset),
                    language,
                    octets,
                };
            }
            (0, false) => {
                assembled.attribute = String::from(attribute);
                assembled.octets.extend_from_slice(value.as_bytes());
            }
            (_, true) => assembled.octets.extend(extended_section(value).map_err(defect)?),
            (_, false) => assembled.octets.extend_from_slice(value.as_bytes()),
        }
    }
    Ok(assembled)
}
