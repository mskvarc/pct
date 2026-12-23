//! The charset of an extended value, and the decoding of octets in the charsets the crate knows.

use crate::{
    rfc8187::{DecodeError, DecodeErrorKind, hash_ignoring_ascii_case},
    utf8,
};
use alloc::{borrow::Cow, string::String};
use core::{
    fmt,
    hash::{Hash, Hasher},
};
#[cfg(feature = "encoding_rs")]
use encoding_rs::{DecoderResult, Encoding, REPLACEMENT, UTF_16BE, UTF_16LE};

/// The names and aliases of the known charsets in the IANA Character Sets registry.
const NAMES: [(&str, KnownCharset); 21] = [
    ("UTF-8", KnownCharset::Utf8),
    ("csUTF8", KnownCharset::Utf8),
    ("US-ASCII", KnownCharset::UsAscii),
    ("iso-ir-6", KnownCharset::UsAscii),
    ("ANSI_X3.4-1968", KnownCharset::UsAscii),
    ("ANSI_X3.4-1986", KnownCharset::UsAscii),
    ("ISO_646.irv:1991", KnownCharset::UsAscii),
    ("ISO646-US", KnownCharset::UsAscii),
    ("us", KnownCharset::UsAscii),
    ("IBM367", KnownCharset::UsAscii),
    ("cp367", KnownCharset::UsAscii),
    ("csASCII", KnownCharset::UsAscii),
    ("ISO-8859-1", KnownCharset::Iso8859_1),
    ("ISO_8859-1", KnownCharset::Iso8859_1),
    ("ISO_8859-1:1987", KnownCharset::Iso8859_1),
    ("iso-ir-100", KnownCharset::Iso8859_1),
    ("latin1", KnownCharset::Iso8859_1),
    ("l1", KnownCharset::Iso8859_1),
    ("IBM819", KnownCharset::Iso8859_1),
    ("CP819", KnownCharset::Iso8859_1),
    ("csISOLatin1", KnownCharset::Iso8859_1),
];

/// The charset of an extended value, spelled as written.
///
/// [`Charset::new`] takes a non-empty run of `mime-charsetc`. The charset of a value parsed with
/// [`ParseOptions`](crate::rfc8187::ParseOptions) that allow it may also be empty, or, in an RFC 2231 parameter, hold
/// the `.` and `:` of registered names such as `ISO_8859-1:1987`.
///
/// Charsets compare ASCII case-insensitively (RFC 2978 section 2.3), so `utf-8` equals [`Charset::UTF_8`].
///
/// ```
/// use pct::rfc8187::{Charset, KnownCharset};
///
/// let latin1 = Charset::new("Latin1").ok_or("not a charset")?;
/// assert_eq!(latin1.known(), Some(KnownCharset::Iso8859_1));
/// assert_eq!(Charset::new("utf-8"), Some(Charset::UTF_8));
/// assert_eq!(Charset::new("UTF 8"), None);
/// # Ok::<(), &str>(())
/// ```
#[derive(Clone, Copy)]
pub struct Charset<'a>(&'a str);

// Shows the name alone; a derive would wrap it in `Charset(..)`.
impl fmt::Debug for Charset<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.0, f)
    }
}

impl<'a> Charset<'a> {
    /// UTF-8, the charset every producer must use (RFC 8187 section 3.2.1).
    pub const UTF_8: Charset<'static> = Charset("UTF-8");

    /// `text` as a charset, if it is a non-empty run of RFC 8187 `mime-charsetc`: ALPHA, DIGIT and
    /// ``!#$%&+-^_`{}~``.
    #[must_use]
    pub const fn new(text: &'a str) -> Option<Charset<'a>> {
        let mut rest = text.as_bytes();
        while let [byte, tail @ ..] = rest {
            if !is_mime_charsetc(*byte) {
                return None;
            }
            rest = tail;
        }
        if text.is_empty() { None } else { Some(Charset(text)) }
    }

    /// `text` as a charset without the check of [`new`](Charset::new): the charset of a parsed value, which the parse
    /// checked under its options, so it is empty or holds `.` and `:` when those allowed it.
    pub(crate) const fn from_parsed(text: &'a str) -> Charset<'a> {
        Charset(text)
    }

    /// The charset as written.
    #[must_use]
    pub const fn as_str(&self) -> &'a str {
        self.0
    }

    /// The charset when the crate can decode it: an IANA name or alias of UTF-8, US-ASCII or ISO-8859-1.
    ///
    /// Aliases that hold a character outside `mime-charsetc`, such as `ANSI_X3.4-1968` and `ISO_8859-1:1987`, never
    /// appear in an RFC 8187 value; they can appear in an RFC 2231 parameter.
    #[must_use]
    pub fn known(&self) -> Option<KnownCharset> {
        NAMES.iter().find(|(name, _)| name.eq_ignore_ascii_case(self.0)).map(|&(_, known)| known)
    }
}

// Charsets compare ASCII case-insensitively, so a derive, which compares the spelling, would be wrong.
impl PartialEq for Charset<'_> {
    fn eq(&self, other: &Charset<'_>) -> bool {
        self.0.eq_ignore_ascii_case(other.0)
    }
}

impl Eq for Charset<'_> {}

// Hashes the lowercase spelling, so that charsets equal ignoring case hash equally.
impl Hash for Charset<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        hash_ignoring_ascii_case(self.0, state);
    }
}

/// A charset the crate decodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum KnownCharset {
    /// UTF-8, decoded strictly.
    Utf8,
    /// US-ASCII: every octet below 0x80.
    UsAscii,
    /// ISO-8859-1, each octet the code point of the same value; not windows-1252.
    Iso8859_1,
}

impl KnownCharset {
    /// The preferred MIME name of the charset in the IANA registry.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            KnownCharset::Utf8 => "UTF-8",
            KnownCharset::UsAscii => "US-ASCII",
            KnownCharset::Iso8859_1 => "ISO-8859-1",
        }
    }
}

/// Whether `byte` is an RFC 8187 `mime-charsetc`: ALPHA, DIGIT or ``!#$%&+-^_`{}~``.
pub(crate) const fn is_mime_charsetc(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' | b'!' | b'#' | b'$' | b'%' | b'&' | b'+' | b'-' | b'^' | b'_' | b'`' | b'{' | b'}' | b'~')
}

/// `octets` decoded strictly from `charset`.
pub(crate) fn decode_known(charset: Option<KnownCharset>, octets: Cow<'_, [u8]>) -> Result<Cow<'_, str>, DecodeError> {
    match charset {
        None => Err(DecodeError::new(DecodeErrorKind::UnsupportedCharset, 0)),
        Some(KnownCharset::Utf8) => utf8::cow_str(octets).map_err(|error| DecodeError::new(DecodeErrorKind::InvalidUtf8, error.valid_up_to())),
        Some(KnownCharset::UsAscii) => match octets.iter().position(|octet| !octet.is_ascii()) {
            Some(at) => Err(DecodeError::new(DecodeErrorKind::NonAscii, at)),
            None => Ok(utf8::cow_str_lossy(octets)),
        },
        Some(KnownCharset::Iso8859_1) => Ok(latin1(octets)),
    }
}

/// `octets` decoded from `charset`, each octet that is invalid there replaced by U+FFFD.
pub(crate) fn decode_known_lossy(charset: Option<KnownCharset>, octets: Cow<'_, [u8]>) -> Result<Cow<'_, str>, DecodeError> {
    match charset {
        None => Err(DecodeError::new(DecodeErrorKind::UnsupportedCharset, 0)),
        Some(KnownCharset::Utf8) => Ok(utf8::cow_str_lossy(octets)),
        Some(KnownCharset::UsAscii) if octets.is_ascii() => Ok(utf8::cow_str_lossy(octets)),
        Some(KnownCharset::UsAscii) => Ok(Cow::Owned(
            octets
                .iter()
                .map(|&octet| if octet.is_ascii() { char::from(octet) } else { char::REPLACEMENT_CHARACTER })
                .collect(),
        )),
        Some(KnownCharset::Iso8859_1) => Ok(latin1(octets)),
    }
}

/// `octets` decoded from ISO-8859-1, borrowed when they are ASCII.
fn latin1(octets: Cow<'_, [u8]>) -> Cow<'_, str> {
    if octets.is_ascii() {
        return utf8::cow_str_lossy(octets);
    }
    Cow::Owned(octets.iter().copied().map(char::from).collect::<String>())
}

/// `octets` decoded strictly from `charset`, through `encoding_rs` when the crate does not know it.
///
/// `encoding_rs` reads WHATWG labels, under which an ISO or TIS charset such as `iso-8859-9` names the Windows code
/// page that extends it, with letters at 0x80 to 0x9F. Unless the label names the code page itself, those octets decode
/// as the C1 controls of the charset the label names.
#[cfg(feature = "encoding_rs")]
pub(crate) fn decode_with_encoding_rs<'b>(charset: Charset<'_>, octets: Cow<'b, [u8]>) -> Result<Cow<'b, str>, DecodeError> {
    let unsupported = DecodeError::new(DecodeErrorKind::UnsupportedCharset, 0);
    if let Some(known) = charset.known() {
        return decode_known(Some(known), octets);
    }
    // `ascii` is no IANA name, but WHATWG makes it a label of windows-1252; it names US-ASCII all the same.
    if charset.as_str().eq_ignore_ascii_case("ascii") {
        return decode_known(Some(KnownCharset::UsAscii), octets);
    }
    // RFC 2781 section 4.3: UTF-16 is big-endian unless a byte order mark says otherwise, and the mark is no part of
    // the text. ISO-10646-UCS-2, alias csUnicode, is in network byte order (the IANA registry), so a leading U+FEFF is
    // a character, as under UTF-16BE. WHATWG reads all three names as little-endian and keeps the mark.
    let name = charset.as_str();
    let utf16 = name.eq_ignore_ascii_case("UTF-16");
    if utf16 || name.eq_ignore_ascii_case("ISO-10646-UCS-2") || name.eq_ignore_ascii_case("csUnicode") {
        let (encoding, mark) = match octets.get(..2) {
            Some([0xFF, 0xFE]) if utf16 => (UTF_16LE, 2),
            Some([0xFE, 0xFF]) if utf16 => (UTF_16BE, 2),
            Some(_) | None => (UTF_16BE, 0),
        };
        let mut text = String::new();
        decode_run(encoding, octets.get(mark..).unwrap_or_default(), mark, &mut text)?;
        return Ok(Cow::Owned(text));
    }
    let encoding = Encoding::for_label(charset.as_str().as_bytes()).ok_or(unsupported)?;
    // WHATWG maps the labels of ISO-2022-KR, ISO-2022-CN and HZ-GB-2312 to an encoding that decodes nothing.
    if encoding == REPLACEMENT {
        return Err(unsupported);
    }
    let label = charset.as_str().to_ascii_lowercase();
    let code_page_named = ["windows-", "x-cp", "cp", "dos-"].iter().any(|prefix| label.starts_with(prefix));
    let c1_controls = encoding.name().starts_with("windows-") && !code_page_named;
    let mut text = String::new();
    let mut start = 0;
    for (at, &octet) in octets.iter().enumerate() {
        if c1_controls && (0x80..=0x9F).contains(&octet) {
            decode_run(encoding, octets.get(start..at).unwrap_or_default(), start, &mut text)?;
            text.push(char::from(octet));
            start = at + 1;
        }
    }
    decode_run(encoding, octets.get(start..).unwrap_or_default(), start, &mut text)?;
    Ok(Cow::Owned(text))
}

/// Appends `run`, which starts at octet `offset` of the value, decoded strictly from `encoding` to `text`.
#[cfg(feature = "encoding_rs")]
fn decode_run(encoding: &'static Encoding, run: &[u8], offset: usize, text: &mut String) -> Result<(), DecodeError> {
    let mut decoder = encoding.new_decoder_without_bom_handling();
    let malformed = |at: usize| DecodeError::new(DecodeErrorKind::Malformed, offset + at);
    let capacity = decoder.max_utf8_buffer_length_without_replacement(run.len()).ok_or(malformed(0))?;
    text.reserve(capacity);
    let (result, read) = decoder.decode_to_string_without_replacement(run, text, true);
    match result {
        DecoderResult::InputEmpty => Ok(()),
        DecoderResult::Malformed(bad, after) => Err(malformed(read.saturating_sub(usize::from(bad)).saturating_sub(usize::from(after)))),
        DecoderResult::OutputFull => Err(malformed(read)),
    }
}

#[cfg(test)]
mod tests {
    use crate::rfc8187::{
        Charset,
        DecodeErrorKind,
        KnownCharset,
        charset::{NAMES, decode_known, decode_known_lossy},
    };
    use std::{
        borrow::Cow,
        collections::hash_map::DefaultHasher,
        hash::{BuildHasher, BuildHasherDefault},
    };

    #[test]
    fn every_registered_name_is_known_in_any_case() {
        for (name, known) in NAMES {
            let charset = Charset::from_parsed(name);
            assert_eq!(charset.known(), Some(known), "{name}");
            assert_eq!(Charset::from_parsed(&name.to_ascii_lowercase()).known(), Some(known), "{name}");
        }
        assert_eq!(Charset::new("windows-1252").and_then(|charset| charset.known()), None);
        assert_eq!(KnownCharset::Iso8859_1.name(), "ISO-8859-1");
    }

    #[test]
    fn names_take_mime_charset_characters_only() {
        assert_eq!(Charset::new("x%y{z}").map(|charset| charset.as_str()), Some("x%y{z}"));
        for bad in ["", "a b", "a'b", "a.b", "a:b", "é"] {
            assert_eq!(Charset::new(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn equal_charsets_hash_equally() {
        let hasher = BuildHasherDefault::<DefaultHasher>::default();
        let (a, b) = (Charset::from_parsed("Utf-8"), Charset::from_parsed("uTF-8"));
        assert_eq!(a, b);
        assert_eq!(hasher.hash_one(a), hasher.hash_one(b));
    }

    #[test]
    fn latin1_is_not_windows_1252() {
        let decoded = decode_known(Some(KnownCharset::Iso8859_1), Cow::Borrowed(b"\x80\xE9")).unwrap();
        assert_eq!(decoded, "\u{80}é");
        assert!(matches!(
            decode_known(Some(KnownCharset::Iso8859_1), Cow::Borrowed(b"abc")),
            Ok(Cow::Borrowed("abc"))
        ));
    }

    #[test]
    fn errors_name_the_first_bad_octet() {
        fn kind_at(charset: Option<KnownCharset>, octets: &[u8]) -> Result<(), (DecodeErrorKind, usize)> {
            decode_known(charset, Cow::Borrowed(octets))
                .map(|_| ())
                .map_err(|error| (error.kind(), error.index()))
        }
        assert_eq!(kind_at(Some(KnownCharset::Utf8), b"ab\xC3("), Err((DecodeErrorKind::InvalidUtf8, 2)));
        assert_eq!(kind_at(Some(KnownCharset::UsAscii), b"ab\xC3"), Err((DecodeErrorKind::NonAscii, 2)));
        assert_eq!(kind_at(None, b"ab"), Err((DecodeErrorKind::UnsupportedCharset, 0)));
        assert_eq!(
            decode_known_lossy(Some(KnownCharset::UsAscii), Cow::Borrowed(b"a\xC3\xA9")).unwrap(),
            "a\u{FFFD}\u{FFFD}"
        );
        assert_eq!(decode_known_lossy(Some(KnownCharset::Utf8), Cow::Borrowed(b"a\xC3")).unwrap(), "a\u{FFFD}");
    }
}
