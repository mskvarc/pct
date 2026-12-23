//! Every fast path against the oracle and the algebraic properties of the API, on inputs biased towards `%`, hex
//! digits, delimiters and multi-byte UTF-8.

#[cfg(feature = "rfc2231")]
use crate::rfc2231::{self, Assembler, Limits, Param, ParamError};
#[cfg(feature = "rfc8187")]
use crate::rfc8187::{self, DecodeError, ExtValue, KnownCharset, ParseOptions};
use crate::{
    AsciiCase,
    DecodedKey,
    Encoder,
    HexCase,
    NonAscii,
    NormalizedKey,
    Normalizer,
    Pct,
    PctBuf,
    Percent,
    Set,
    Space,
    decode,
    decode_lenient,
    form::{self, Serializer},
    hex,
    http,
    oracle,
    rfc3986,
    rfc3987,
    rfc8141,
    rfc9651,
    whatwg,
};
use core::hash::{Hash, Hasher};
#[cfg(feature = "encoding_rs")]
use encoding_rs::{BIG5, EUC_JP, EUC_KR, Encoding, GB18030, GBK, ISO_2022_JP, REPLACEMENT, SHIFT_JIS, UTF_8, UTF_16BE, WINDOWS_1252, X_USER_DEFINED};
#[cfg(feature = "rfc8187")]
use proptest::option;
use proptest::{
    arbitrary::any,
    collection,
    prop_assert,
    prop_assert_eq,
    prop_oneof,
    proptest,
    sample::select,
    strategy::{Just, Strategy},
    test_runner::Config as ProptestConfig,
};
use std::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

/// Characters that exercise the scanners: `%`, hex digits, delimiters, controls, and non-ASCII of every UTF-8 length,
/// including the bidirectional formatting characters and private use.
const POOL: &[char] = &[
    '%',
    '%',
    '0',
    '7',
    '9',
    'a',
    'A',
    'e',
    'E',
    'f',
    'F',
    'g',
    'z',
    'Z',
    '+',
    ' ',
    '/',
    '?',
    '#',
    '&',
    '=',
    ';',
    ',',
    '\'',
    '"',
    '{',
    '}',
    '[',
    '|',
    '~',
    '-',
    '.',
    '_',
    '*',
    '\0',
    '\t',
    '\u{7F}',
    '\u{80}',
    '\u{85}',
    'é',
    'ß',
    '€',
    '\u{200E}',
    '\u{202E}',
    '\u{E000}',
    '\u{FFFD}',
    '\u{FFFE}',
    '😀',
    '\u{10FFFD}',
];

/// Text from the pool, with arbitrary characters mixed in.
fn text() -> impl Strategy<Value = String> {
    collection::vec(prop_oneof![6 => select(POOL), 1 => any::<char>()], 0..80).prop_map(String::from_iter)
}

/// Text of escapes of any octet in either case, escaped UTF-8 sequences and pool characters, with a `%` that starts no
/// escape now and then.
fn escaped_text() -> impl Strategy<Value = String> {
    prop_oneof![9 => valid_text(), 1 => (valid_text(), valid_text()).prop_map(|(head, tail)| format!("{head}%{tail}"))]
}

/// Valid percent-encoded text: escapes of any octet in either case, escaped UTF-8 sequences and pool characters other
/// than `%`.
fn valid_text() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        3 => any::<u8>().prop_map(|octet| format!("%{octet:02X}")),
        1 => any::<u8>().prop_map(|octet| format!("%{octet:02x}")),
        2 => any::<char>().prop_map(|c| escape_all(&c.to_string())),
        4 => select(POOL).prop_map(|c| if c == '%' { String::from("%25") } else { String::from(c) }),
    ];
    collection::vec(piece, 0..40).prop_map(|pieces| pieces.concat())
}

/// Valid text that holds no escape of an ASCII octet: escapes of the octets from `0x80` in either case, escaped UTF-8
/// sequences of non-ASCII characters, and pool characters other than `%`.
fn text_without_ascii_escapes() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        2 => (0x80..=0xFFu8).prop_map(|octet| format!("%{octet:02X}")),
        1 => (0x80..=0xFFu8).prop_map(|octet| format!("%{octet:02x}")),
        2 => any::<char>().prop_filter("non-ASCII", |c| !c.is_ascii()).prop_map(|c| escape_all(&c.to_string())),
        4 => select(POOL).prop_map(|c| if c == '%' { String::new() } else { String::from(c) }),
    ];
    collection::vec(piece, 0..40).prop_map(|pieces| pieces.concat())
}

/// Valid ASCII text whose escapes have upper-case hex digits: escapes of any octet, escaped UTF-8 sequences, and the
/// ASCII pool characters other than `%`.
fn ascii_text_with_uppercase_escapes() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        3 => any::<u8>().prop_map(|octet| format!("%{octet:02X}")),
        2 => any::<char>().prop_map(|c| escape_all(&c.to_string())),
        4 => select(POOL).prop_map(|c| if c.is_ascii() && c != '%' { String::from(c) } else { String::new() }),
    ];
    collection::vec(piece, 0..40).prop_map(|pieces| pieces.concat())
}

/// An encoder of the `rfc8141` module.
type UrnEncoder = for<'a> fn(&'a str) -> rfc8141::EncodedComponent<'a>;

/// A set of random ASCII members and a random non-ASCII policy.
fn set() -> impl Strategy<Value = Set> {
    let policies = vec![NonAscii::Escape, NonAscii::Ucschar, NonAscii::UcscharOrPrivate, NonAscii::Keep];
    (any::<u128>(), select(policies)).prop_map(|(bits, policy)| {
        (0..128u8)
            .filter(|&byte| bits >> byte & 1 != 0)
            .fold(Set::EMPTY, Set::add)
            .with_non_ascii(policy)
    })
}

/// The named sets of the crate.
fn named_set() -> impl Strategy<Value = Set> {
    select(vec![
        rfc3986::UNRESERVED,
        rfc3986::SEGMENT,
        rfc3986::PATH,
        rfc3986::QUERY,
        rfc3986::REG_NAME,
        rfc3987::IUNRESERVED,
        rfc3987::IPCHAR,
        rfc3987::IQUERY,
        http::TCHAR,
        http::ATTR_CHAR,
        Set::ALL_ASCII,
        Set::EMPTY,
    ])
}

/// A named encoder, or one of random set and policies.
fn encoder() -> impl Strategy<Value = Encoder> {
    let named = select(vec![
        whatwg::C0_CONTROL,
        whatwg::FRAGMENT,
        whatwg::QUERY,
        whatwg::SPECIAL_QUERY,
        whatwg::PATH,
        whatwg::USERINFO,
        whatwg::COMPONENT,
        whatwg::FORM,
        whatwg::MULTIPART_NAME,
        rfc9651::DISPLAY_STRING,
        rfc3986::SEGMENT.encoder(),
        rfc3987::IQUERY.encoder(),
    ]);
    let built = (
        prop_oneof![set(), named_set()],
        select(&[HexCase::Upper, HexCase::Lower][..]),
        select(&[Percent::Escape, Percent::KeepEscapes, Percent::Keep][..]),
        select(&[Space::FromSet, Space::Plus][..]),
    )
        .prop_map(|(set, case, percent, space)| set.encoder().with_hex_case(case).with_percent(percent).with_space(space));
    prop_oneof![named, built]
}

/// A normalizer decoding a random or named set, in either case.
fn normalizer() -> impl Strategy<Value = Normalizer> {
    (prop_oneof![set(), named_set()], select(&[AsciiCase::Preserve, AsciiCase::Lower][..]))
        .prop_map(|(set, case)| Normalizer::RFC3986.with_decode_set(set).with_ascii_case(case))
}

/// Every octet of the UTF-8 of `text` as an uppercase escape.
fn escape_all(text: &str) -> String {
    text.bytes()
        .map(|octet| hex::encode_byte(octet, HexCase::Upper))
        .map(|escape| String::from_utf8_lossy(&escape).into_owned())
        .collect()
}

/// At least 1 024 cases, or `PROPTEST_CASES` when it asks for more; 4 under Miri.
fn config() -> ProptestConfig {
    let default = ProptestConfig::default();
    ProptestConfig {
        cases: if cfg!(miri) { 4 } else { default.cases.max(1_024) },
        ..default
    }
}

/// A hasher that records every call with its length, so that values hashed through different calls differ.
#[derive(Default)]
struct CallSensitive(Vec<u8>);

impl Hasher for CallSensitive {
    fn write(&mut self, bytes: &[u8]) {
        self.0.extend(u64::try_from(bytes.len()).unwrap_or(u64::MAX).to_le_bytes());
        self.0.extend_from_slice(bytes);
    }

    fn finish(&self) -> u64 {
        0
    }
}

/// The calls `hash` makes on a [`CallSensitive`] hasher.
fn calls(hash: impl FnOnce(&mut CallSensitive)) -> Vec<u8> {
    let mut hasher = CallSensitive::default();
    hash(&mut hasher);
    hasher.0
}

/// `text` with the case of its hex digits after `%` flipped where `flips` has a set bit.
fn flip_hex_case(text: &str, flips: u64) -> String {
    let mut out = String::new();
    let mut after_percent = 0u8;
    for (k, c) in text.chars().enumerate() {
        let flip = flips >> (k % 64) & 1 != 0;
        out.push(if after_percent > 0 && flip && c.is_ascii_hexdigit() {
            if c.is_ascii_uppercase() {
                c.to_ascii_lowercase()
            } else {
                c.to_ascii_uppercase()
            }
        } else {
            c
        });
        after_percent = if c == '%' { 2 } else { after_percent.saturating_sub(1) };
    }
    out
}

/// Charsets of extended values: the known charsets in odd cases, other `mime-charset` names, and, one time in twenty,
/// an empty charset or one with a character that no `mime-charset` holds.
#[cfg(feature = "rfc8187")]
fn ext_charset() -> impl Strategy<Value = &'static str> {
    prop_oneof![
        19 => select(&["UTF-8", "utf-8", "uTf-8", "csUTF8", "ISO-8859-1", "iso-8859-1", "Latin1", "l1", "US-ASCII", "us", "windows-1252", "Shift_JIS", "x%y", "{}~"][..]),
        1 => select(&["", "UTF 8", "a.b", "a:b", "é", "\"x"][..]),
    ]
}

/// Languages of extended values: none, well-formed tags in any case, private-use and grandfathered tags, and, one time
/// in ten, a malformed one, some of them made only of `attr-char` or with `{` and `}`.
#[cfg(feature = "rfc8187")]
fn ext_language() -> impl Strategy<Value = &'static str> {
    prop_oneof![
        9 => select(&["", "", "en", "EN-us", "de-CH-1996", "zh-Hant-TW", "x-private", "i-klingon", "sgn-BE-FR"][..]),
        1 => select(&["en_US", "a", "abcdefghi", "en-", "-en", "1234", "{x}", "en US", "en;q", "é"][..]),
    ]
}

/// One `attr-char`, or an escape of any octet in either case.
#[cfg(feature = "rfc8187")]
fn value_piece() -> impl Strategy<Value = String> {
    prop_oneof![
        12 => select(&b"!#$&+-.^_`|~09AFZafz"[..]).prop_map(|byte| String::from(char::from(byte))),
        5 => any::<u8>().prop_map(|octet| format!("%{octet:02X}")),
        2 => any::<u8>().prop_map(|octet| format!("%{octet:02x}")),
    ]
}

/// `value-chars`, and, one time in ten, text with pieces that no `value-chars` holds: a `%` that starts no escape, a
/// space, `"`, `;`, `'`, `{`, `}`, `*`, or non-ASCII.
#[cfg(feature = "rfc8187")]
fn ext_value_chars() -> impl Strategy<Value = String> {
    let faulty = prop_oneof![
        value_piece(),
        select(&["%", "%4", "%zz", "%G0", " ", "\"", ";", "'", "{", "}", "*", "é"][..]).prop_map(String::from),
    ];
    prop_oneof![
        9 => collection::vec(value_piece(), 0..24).prop_map(|pieces| pieces.concat()),
        1 => collection::vec(faulty, 1..24).prop_map(|pieces| pieces.concat()),
    ]
}

/// Candidate extended values, most of them valid: `charset'language'value-chars` from the generators above, now and
/// then quoted, and one time in ten text after a prefix that may lack a delimiter or hold a third `'`.
#[cfg(feature = "rfc8187")]
fn ext_value_candidate() -> impl Strategy<Value = String> {
    prop_oneof![
        16 => (ext_charset(), ext_language(), ext_value_chars()).prop_map(|(charset, language, value)| format!("{charset}'{language}'{value}")),
        2 => (ext_charset(), ext_language(), ext_value_chars()).prop_map(|(charset, language, value)| format!("\"{charset}'{language}'{value}\"")),
        2 => (
            select(&["UTF-8''", "utf-8'en'", "x%y'de-CH'", "''", "UTF-8'en_US'", "UTF 8''", "a'b", ""][..]),
            prop_oneof![text(), escaped_text()],
        )
            .prop_map(|(prefix, text)| format!("{prefix}{text}")),
    ]
}

/// The leniencies that bits 0 to 3 of `bits` turn on.
#[cfg(feature = "rfc8187")]
const fn leniencies(bits: u8) -> oracle::Leniencies {
    oracle::Leniencies {
        quoted: bits & 1 != 0,
        empty_charset: bits & 2 != 0,
        attribute_chars: bits & 4 != 0,
        malformed_language: bits & 8 != 0,
    }
}

/// The options with `leniencies` turned on, each through its setter.
#[cfg(feature = "rfc8187")]
const fn parse_options(leniencies: oracle::Leniencies) -> ParseOptions {
    let mut options = ParseOptions::new();
    if leniencies.quoted {
        options = options.allow_quoted();
    }
    if leniencies.empty_charset {
        options = options.allow_empty_charset();
    }
    if leniencies.attribute_chars {
        options = options.allow_rfc2231_attribute_chars();
    }
    if leniencies.malformed_language {
        options = options.allow_malformed_language();
    }
    options
}

/// The parts of an extended value, as the oracle gives them.
#[cfg(feature = "rfc8187")]
fn ext_parts<S: AsRef<str>>(value: &ExtValue<S>) -> oracle::ExtParts {
    oracle::ExtParts {
        charset: value.charset().as_str().to_string(),
        language_raw: value.language_raw().map(String::from),
        language: value.language().map(|language| language.as_str().to_string()),
        octets: value.octets().into_owned(),
    }
}

/// A decoding as the oracle gives it.
#[cfg(feature = "rfc8187")]
fn decoded(result: Result<Cow<'_, str>, DecodeError>) -> oracle::Decoded {
    result.map(Cow::into_owned).map_err(|error| (error.kind(), error.index()))
}

/// The known charsets, in the order of [`oracle::Decodings::known`].
#[cfg(feature = "rfc8187")]
const KNOWN: [KnownCharset; 3] = [KnownCharset::Utf8, KnownCharset::UsAscii, KnownCharset::Iso8859_1];

/// Every decoding of the extended value `value`.
#[cfg(feature = "rfc8187")]
fn ext_decodings<S: AsRef<str>>(value: &ExtValue<S>) -> oracle::Decodings {
    oracle::Decodings {
        strict: decoded(value.decode()),
        lossy: decoded(value.decode_lossy()),
        known: KNOWN.map(|charset| decoded(value.decode_as(charset))),
        #[cfg(feature = "encoding_rs")]
        any: decoded(value.decode_any_charset()),
    }
}

/// Every decoding of the RFC 2231 parameter `param`.
#[cfg(feature = "rfc2231")]
fn param_decodings(param: &Param<'_>) -> oracle::Decodings {
    oracle::Decodings {
        strict: decoded(param.decode()),
        lossy: decoded(param.decode_lossy()),
        known: KNOWN.map(|charset| decoded(param.decode_as(charset))),
        #[cfg(feature = "encoding_rs")]
        any: decoded(param.decode_any_charset()),
    }
}

/// The parameter `param` as the oracle assembles it, or its error with the attribute in lower case, after checking its
/// decodings against the oracle.
#[cfg(feature = "rfc2231")]
fn assembled(param: Result<Param<'_>, ParamError<'_>>) -> Result<oracle::Assembled, oracle::Unassembled> {
    match param {
        Ok(param) => {
            assert_eq!(
                param_decodings(&param),
                oracle::decodings(param.charset().map(|charset| charset.as_str()), param.octets())
            );
            Ok(oracle::Assembled {
                attribute: param.attribute().to_string(),
                charset: param.charset().map(|charset| charset.as_str().to_string()),
                language: param.language_raw().map(String::from),
                octets: param.octets().to_vec(),
            })
        }
        Err(error) => Err((error.attribute().to_ascii_lowercase(), error.section(), error.kind())),
    }
}

/// The parameters `params` pushed in order to an assembler with the limits `max_params` and `max_sections`: whether
/// each push is taken, and the assembled parameters.
#[cfg(feature = "rfc2231")]
fn assemble(params: &[(&str, &str)], max_params: usize, max_sections: u32) -> oracle::Assembly {
    let mut assembler = Assembler::with_limits(Limits::new().with_max_params(max_params).with_max_sections(max_sections));
    let pushes = params.iter().map(|(name, value)| assembler.push(name, value).is_ok()).collect();
    (pushes, assembler.finish().map(assembled).collect())
}

/// Parameter names around a few attributes in mixed case: extended, numbered, and numbered and extended, and one time in
/// five a plain name, a section with a leading zero or a sign, one that overflows a `u32`, or no RFC 2231 name at all.
/// `boundary` and `charset` keep their plain values.
#[cfg(feature = "rfc2231")]
fn rfc2231_name() -> impl Strategy<Value = String> {
    let attribute = prop_oneof![
        9 => select(&["a", "A", "title", "TITLE", "Title"][..]),
        1 => select(&["boundary", "Charset", "a b", "é", ""][..]),
    ];
    let suffix = prop_oneof![
        8 => select(&["*", "*0", "*0*", "*1", "*1*", "*2", "*2*", "*3*"][..]),
        2 => select(&["", "*01", "*00", "*1x", "**", "*0*1", "*-1", "*+1", "*4294967295", "*4294967296"][..]),
    ];
    (attribute, suffix).prop_map(|(attribute, suffix)| format!("{attribute}{suffix}"))
}

/// Values of RFC 2231 parameters: initial values with blank, registered and malformed charsets and languages,
/// `value-chars`, plain text, and values with a defect.
#[cfg(feature = "rfc2231")]
fn rfc2231_value() -> impl Strategy<Value = String> {
    let charset = prop_oneof![
        9 => select(&["", "UTF-8", "us-ascii", "ISO_8859-1:1987", "ANSI_X3.4-1968", "x{y}", "windows-1252"][..]),
        1 => select(&["UTF 8", "a;b", "\"UTF-8"][..]),
    ];
    let language = prop_oneof![
        9 => select(&["", "en", "en-us", "en_US", "{x}"][..]),
        1 => select(&["a;b", "a b", "%41"][..]),
    ];
    prop_oneof![
        4 => (charset, language, ext_value_chars()).prop_map(|(charset, language, value)| format!("{charset}'{language}'{value}")),
        3 => ext_value_chars(),
        2 => text(),
        1 => select(&["UTF-8'a", "''a%2", "b'c", "UTF-8'a;b'x", "\"UTF-8''a\""][..]).prop_map(String::from),
    ]
}

/// The sections of one value: an attribute in any case, sections 0 to at most 4, each extended or plain, and an
/// extended section 0 that starts with `charset'language'`.
#[cfg(feature = "rfc2231")]
fn rfc2231_sections() -> impl Strategy<Value = Vec<(String, String)>> {
    let attribute = select(&["a", "A", "title", "TITLE", "Title"][..]);
    let charset = select(&["", "UTF-8", "us-ascii", "ISO_8859-1:1987", "x{y}"][..]);
    let language = select(&["", "en", "en_US"][..]);
    let sections = collection::vec((any::<bool>(), prop_oneof![4 => ext_value_chars(), 1 => text()]), 1..5);
    (attribute, charset, language, sections).prop_map(|(attribute, charset, language, sections)| {
        sections
            .into_iter()
            .enumerate()
            .map(|(number, (extended, value))| match (number, extended) {
                (0, true) => (format!("{attribute}*0*"), format!("{charset}'{language}'{value}")),
                (_, true) => (format!("{attribute}*{number}*"), value),
                (_, false) => (format!("{attribute}*{number}"), value),
            })
            .collect()
    })
}

/// The parameters of one header field in any order: up to three values in sections, which may share an attribute, and
/// up to four parameters of any name.
#[cfg(feature = "rfc2231")]
fn rfc2231_params() -> impl Strategy<Value = Vec<(String, String)>> {
    (
        collection::vec(rfc2231_sections(), 0..3),
        collection::vec((rfc2231_name(), rfc2231_value()), 0..5),
    )
        .prop_map(|(sections, others)| sections.into_iter().flatten().chain(others).collect::<Vec<_>>())
        .prop_shuffle()
}

/// Charset labels to decode through `encoding_rs`: names of the known charsets, one with `.` and `:` that only RFC 2231
/// takes, `ascii`, the UTF-16 labels, Windows code pages named as such and through ISO and TIS labels, other single-byte
/// and multi-byte encodings, a stateful one, labels of the replacement encoding, an unknown label and a blank one.
#[cfg(all(feature = "encoding_rs", feature = "rfc2231"))]
const LABELS: &[&str] = &[
    "UTF-8",
    "utf8",
    "US-ASCII",
    "ascii",
    "ISO_8859-1:1987",
    "iso8859-1",
    "UTF-16",
    "utf-16",
    "UTF-16LE",
    "utf-16be",
    "windows-1252",
    "CP1250",
    "x-cp1254",
    "dos-874",
    "iso-8859-9",
    "latin5",
    "tis-620",
    "iso-8859-2",
    "koi8-r",
    "ibm866",
    "x-user-defined",
    "Shift_JIS",
    "euc-jp",
    "iso-2022-jp",
    "gbk",
    "gb18030",
    "big5",
    "euc-kr",
    "iso-2022-kr",
    "hz-gb-2312",
    "x-unknown",
    "",
];

/// `octets` as `value-chars`: ASCII letters and digits as they are, every other octet escaped.
#[cfg(all(feature = "encoding_rs", feature = "rfc2231"))]
fn escape_octets(octets: &[u8]) -> String {
    octets
        .iter()
        .map(|&octet| {
            if octet.is_ascii_alphanumeric() {
                char::from(octet).to_string()
            } else {
                format!("%{octet:02X}")
            }
        })
        .collect()
}

/// The encodings a form is serialized in: UTF-8, single-byte and multi-byte legacy encodings, a stateful one, and two
/// whose output encoding is UTF-8.
#[cfg(feature = "encoding_rs")]
fn form_encodings() -> Vec<&'static Encoding> {
    vec![
        UTF_8,
        WINDOWS_1252,
        X_USER_DEFINED,
        SHIFT_JIS,
        EUC_JP,
        ISO_2022_JP,
        GBK,
        GB18030,
        BIG5,
        EUC_KR,
        UTF_16BE,
        REPLACEMENT,
    ]
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn validation_matches_the_oracle(text in escaped_text(), set in prop_oneof![set(), named_set()]) {
        prop_assert_eq!(Pct::new(&text).map(|_| ()).map_err(|error| (error.kind(), error.index())), oracle::validate(&text, None));
        prop_assert_eq!(Pct::new_in(&text, &set).map(|_| ()).map_err(|error| (error.kind(), error.index())), oracle::validate(&text, Some(&set)));
    }

    #[test]
    fn the_const_check_agrees_with_validation(text in escaped_text()) {
        prop_assert_eq!(Pct::new_const(&text).is_some(), Pct::new(&text).is_ok());
    }

    #[test]
    fn one_pass_decoding_matches_validation_and_the_oracle(text in escaped_text()) {
        let decoded = decode(&text);
        prop_assert_eq!(decoded.as_ref().map(|_| ()).map_err(|error| (error.kind(), error.index())), oracle::validate(&text, None));
        prop_assert_eq!(decoded.as_ref().ok().map(|decoded| matches!(decoded, Cow::Borrowed(_))), Pct::new(&text).ok().map(|pct| !pct.has_escapes()));
        if let Ok(decoded) = decoded {
            prop_assert_eq!(&*decoded, &oracle::decode(&text)[..]);
        }
    }

    #[test]
    fn decoding_matches_the_oracle(text in valid_text()) {
        let pct = Pct::new(&text).unwrap();
        let expected = oracle::decode(&text);
        prop_assert_eq!(&*pct.decode(), &expected[..]);
        prop_assert_eq!(pct.decoded_len(), expected.len());
        prop_assert_eq!(pct.decoded_bytes().collect::<Vec<u8>>(), &expected[..]);
        prop_assert_eq!(pct.decoded_bytes().rev().collect::<Vec<u8>>(), expected.iter().rev().copied().collect::<Vec<u8>>());
        let mut out = vec![0; expected.len()];
        prop_assert_eq!(pct.decode_to_slice(&mut out), Ok(expected.len()));
        prop_assert_eq!(&out, &expected);
        prop_assert_eq!(pct.decode_utf8().ok().map(Cow::into_owned), String::from_utf8(expected.clone()).ok());
        prop_assert_eq!(pct.decode_utf8_lossy(), String::from_utf8_lossy(&expected));
        prop_assert_eq!(PctBuf::from(pct).into_decoded(), expected);
        prop_assert_eq!(pct.escape_count(), text.matches('%').count());
    }

    #[test]
    fn lenient_decoding_is_the_whatwg_algorithm(text in prop_oneof![escaped_text(), text()], tail in collection::vec(any::<u8>(), 0..8)) {
        let mut input = text.into_bytes();
        input.extend(tail);
        let expected = oracle::decode_lenient(&input);
        prop_assert_eq!(decode_lenient(&input).collect::<Vec<u8>>(), &expected[..]);
        prop_assert_eq!(&*decode_lenient(&input).into_bytes(), &expected[..]);
        prop_assert_eq!(decode_lenient(&input).into_utf8_lossy(), String::from_utf8_lossy(&expected));
        let lossy = String::from_utf8_lossy(&input);
        let once = rfc3986::normalize_lenient(&lossy).into_owned();
        let twice = rfc3986::normalize_lenient(once.as_str());
        prop_assert_eq!(twice.as_str(), once.as_str());
    }

    #[test]
    fn encoding_matches_the_oracle(text in text(), encoder in encoder()) {
        let expected = oracle::encode(&text, &encoder);
        prop_assert_eq!(encoder.encode(&text).to_string(), expected.as_str());
        prop_assert_eq!(format!("{}", encoder.encode(&text)), expected.as_str());
        prop_assert_eq!(encoder.encode(&text).collect::<String>(), expected.as_str());
        prop_assert_eq!(&*encoder.encode(&text).into_cow(), expected.as_str());
        prop_assert_eq!(encoder.encoded_len(&text), expected.len());
        let mut out = vec![0; expected.len()];
        prop_assert_eq!(encoder.encode_to_slice(&text, &mut out), Ok(expected.len()));
        prop_assert_eq!(&out, expected.as_bytes());
        if !expected.is_empty() {
            prop_assert!(encoder.encode_to_slice(&text, &mut out[..expected.len() - 1]).is_err());
        }
        let octets = oracle::encode_bytes(text.as_bytes(), &encoder);
        prop_assert_eq!(encoder.encode_bytes(text.as_bytes()).to_string(), octets.as_str());
        prop_assert_eq!(format!("{}", encoder.encode_bytes(text.as_bytes())), octets);
    }

    #[test]
    fn escaping_encoders_round_trip(text in text(), set in prop_oneof![set(), named_set()], case in select(&[HexCase::Upper, HexCase::Lower][..])) {
        let encoder = set.encoder().with_hex_case(case);
        let encoded = encoder.encode(&text).to_string();
        let pct = Pct::new_in(&encoded, &set).unwrap();
        prop_assert_eq!(&*pct.decode(), text.as_bytes());
        let octets = encoder.encode_bytes(text.as_bytes()).to_string();
        prop_assert_eq!(&*Pct::new(&octets).unwrap().decode(), text.as_bytes());
        let mut buf = PctBuf::new();
        buf.push_encoded(&text, &encoder);
        prop_assert_eq!(buf.as_str(), encoded);
    }

    #[test]
    fn keeping_escapes_is_idempotent(text in prop_oneof![text(), escaped_text()], set in prop_oneof![set(), named_set()]) {
        let encoder = set.encoder().with_percent(Percent::KeepEscapes);
        let once = encoder.encode(&text).to_string();
        prop_assert_eq!(encoder.encode(&once).to_string(), once.as_str());
        prop_assert!(Pct::new(&once).is_ok());
    }

    #[test]
    fn normalization_matches_the_oracle(text in valid_text(), normalizer in normalizer()) {
        let pct = Pct::new(&text).unwrap();
        let expected = oracle::normalize(&text, &normalizer);
        let normal = pct.normalize_with(&normalizer);
        prop_assert_eq!(normal.as_str(), expected.as_str());
        prop_assert_eq!(pct.normalized_bytes_with(&normalizer).collect::<Vec<u8>>(), expected.clone().into_bytes());
        let twice = normal.normalize_with(&normalizer);
        prop_assert_eq!(twice.as_str(), expected.as_str());
        prop_assert_eq!(pct.is_normalized_with(&normalizer), expected == text);
    }

    #[test]
    fn equivalences_agree_with_their_bytes_and_hashes(text in valid_text(), other in valid_text(), flips in any::<u64>(), encoder in encoder()) {
        let a = Pct::new(&text).unwrap();
        let flipped = flip_hex_case(&text, flips);
        let reencoded = encoder.with_percent(Percent::Escape).with_space(Space::FromSet).encode_bytes(&a.decode()).to_string();
        for b in [Pct::new(&other).unwrap(), Pct::new(&flipped).unwrap(), Pct::new(&reencoded).unwrap(), &a.normalize()] {
            let normal = a.normalized_bytes().eq(b.normalized_bytes());
            prop_assert_eq!(a.eq_normalized(b), normal);
            prop_assert_eq!(a.cmp_normalized(b), a.normalized_bytes().cmp(b.normalized_bytes()));
            prop_assert_eq!(NormalizedKey::new(a) == NormalizedKey::new(b), normal);
            if normal {
                prop_assert_eq!(calls(|h| a.hash_normalized(h)), calls(|h| b.hash_normalized(h)));
                prop_assert_eq!(calls(|h| NormalizedKey::new(a).hash(h)), calls(|h| NormalizedKey::new(b).hash(h)));
            }
            let decoded = a.decode() == b.decode();
            prop_assert_eq!(a.eq_decoded(b), decoded);
            prop_assert_eq!(a.cmp_decoded(b), a.decode().cmp(&b.decode()));
            prop_assert_eq!(DecodedKey::new(a) == DecodedKey::new(b), decoded);
            if decoded {
                prop_assert_eq!(calls(|h| a.hash_decoded(h)), calls(|h| b.hash_decoded(h)));
            }
        }
        prop_assert!(a.eq_normalized(Pct::new(&flipped).unwrap()));
        prop_assert!(a.eq_decoded(Pct::new(&reencoded).unwrap()));
    }

    #[test]
    fn splitting_keeps_every_byte(text in valid_text(), delimiter in select(&b"/&=;g"[..])) {
        let pct = Pct::new(&text).unwrap();
        let pieces: Vec<&str> = pct.split(delimiter).map(Pct::as_str).collect();
        prop_assert_eq!(pieces.join(&*char::from(delimiter).to_string()), text.clone());
        prop_assert!(pieces.iter().all(|piece| !piece.as_bytes().contains(&delimiter)));
        if let Some((head, tail)) = pct.split_once(delimiter) {
            prop_assert_eq!(format!("{}{}{}", head.as_str(), char::from(delimiter), tail.as_str()), text.clone());
        }
    }

    #[test]
    fn iri_mappings_keep_the_octets(text in prop_oneof![text(), escaped_text()]) {
        let uri = rfc3987::to_uri(&text);
        prop_assert!(uri.is_ascii());
        prop_assert_eq!(oracle::decode_lenient(uri.as_bytes()), oracle::decode_lenient(text.as_bytes()));
        if let Ok(pct) = Pct::new(&text) {
            for (iri, query, beyond_ascii) in [
                (rfc3987::to_iri(pct), false, false),
                (rfc3987::to_iri_query(pct), true, false),
                (rfc3987::to_iri_beyond_ascii(pct), false, true),
                (rfc3987::to_iri_query_beyond_ascii(pct), true, true),
            ] {
                prop_assert_eq!(iri.as_str(), oracle::to_iri(&text, query, beyond_ascii));
                prop_assert_eq!(&*iri.decode(), &*pct.decode());
                prop_assert!(!iri.as_str().chars().any(oracle::is_bidi_format) || text.chars().any(oracle::is_bidi_format));
            }
        }
    }

    #[test]
    fn the_mappings_beyond_ascii_match_to_iri_without_ascii_escapes(text in text_without_ascii_escapes()) {
        let pct = Pct::new(&text).unwrap();
        prop_assert_eq!(rfc3987::to_iri_beyond_ascii(pct), rfc3987::to_iri(pct));
        prop_assert_eq!(rfc3987::to_iri_query_beyond_ascii(pct), rfc3987::to_iri_query(pct));
    }

    #[test]
    fn the_mappings_beyond_ascii_map_back_to_the_uri(text in ascii_text_with_uppercase_escapes()) {
        let pct = Pct::new(&text).unwrap();
        for iri in [rfc3987::to_iri_beyond_ascii(pct), rfc3987::to_iri_query_beyond_ascii(pct)] {
            prop_assert_eq!(rfc3987::to_uri(iri.as_str()), text.as_str());
        }
    }

    #[test]
    fn urn_encoders_decode_back_and_stay_in_their_component(text in text()) {
        // Each encoder, the class of its output, and whether that output may start with `/` or `?`.
        let encoders: [(UrnEncoder, Set, bool); 5] = [
            (rfc8141::encode_nss, rfc3986::PCHAR, false),
            (rfc8141::encode_r_component, rfc8141::R_COMPONENT, false),
            (rfc8141::encode_q_component, rfc8141::Q_COMPONENT, false),
            (rfc8141::encode_q_param, rfc8141::Q_COMPONENT.remove(b'&').remove(b'=').remove(b'+'), false),
            (rfc8141::encode_f_component, rfc8141::F_COMPONENT, true),
        ];
        for (encode, set, leading) in encoders {
            let encoded = encode(&text);
            let output = encoded.to_string();
            let pct = Pct::new_in(&output, &set).unwrap();
            prop_assert_eq!(&*pct.decode(), text.as_bytes());
            prop_assert!(pct.is_normalized_with(&rfc8141::NORMALIZER));
            prop_assert_eq!(encoded.encoded_len(), output.len());
            prop_assert!(leading || !output.starts_with(['/', '?']));
        }
    }

    #[test]
    fn uppercase_escapes_normalizes_as_the_urn_normalizer(text in escaped_text()) {
        let mut upper = text.clone();
        rfc8141::uppercase_escapes(&mut upper);
        prop_assert_eq!(upper.len(), text.len());
        if Pct::new(&text).is_ok() {
            prop_assert_eq!(upper.as_str(), oracle::normalize(&text, &rfc8141::NORMALIZER));
        } else {
            prop_assert_eq!(upper.to_ascii_lowercase(), text.to_ascii_lowercase());
        }
    }

    #[test]
    fn display_strings_match_the_rfc(text in text(), input in prop_oneof![text(), escaped_text()]) {
        let serialized = rfc9651::serialize_display_string(&text).to_string();
        prop_assert_eq!(&serialized, &oracle::serialize_display_string(&text));
        prop_assert_eq!(rfc9651::parse_display_string(&serialized).map(|(text, rest)| (text.into_owned(), rest.len())), Ok((text, 0)));
        for candidate in [input.clone(), format!("%\"{input}"), format!("%\"{}\"", input.replace('"', ""))] {
            let parsed = rfc9651::parse_display_string(&candidate).ok().map(|(text, rest)| (text.into_owned(), candidate.len() - rest.len()));
            prop_assert_eq!(parsed, oracle::parse_display_string(&candidate));
        }
    }

    #[test]
    fn forms_match_the_whatwg_parser(input in prop_oneof![text(), escaped_text()]) {
        let parsed: Vec<(Vec<u8>, Vec<u8>)> = form::parse(input.as_bytes())
            .map(|(name, value)| (name.decode().into_owned(), value.decode().into_owned()))
            .collect();
        prop_assert_eq!(parsed, oracle::form_parse(input.as_bytes()));
    }

    #[test]
    fn the_form_serializer_matches_the_whatwg_serializer_and_round_trips(
        prefix in prop_oneof![Just(String::new()), text()],
        pairs in collection::vec((text(), text()), 0..6),
        split in 0usize..6,
        suffix in any::<bool>(),
    ) {
        let mut body = prefix.clone();
        let mut serializer = if suffix { Serializer::for_suffix(&mut body) } else { Serializer::new(&mut body) };
        let (head, tail) = pairs.split_at(split.min(pairs.len()));
        for (name, value) in head {
            serializer.append_pair(name, value);
        }
        serializer.extend_pairs(tail.iter().map(|(name, value)| (name, value)));
        let written = serializer.finish().clone();
        // `new` writes a `&` after text already there; `for_suffix` writes none, as after a `?`.
        let separator = if !suffix && !prefix.is_empty() && !pairs.is_empty() { "&" } else { "" };
        let serialized = oracle::form_serialize(&pairs, |text| text.as_bytes().to_vec());
        prop_assert_eq!(written, format!("{prefix}{separator}{serialized}"));
        let reparsed: Vec<(String, String)> = form::parse(serialized.as_bytes())
            .map(|(name, value)| (name.decode_utf8().unwrap().into_owned(), value.decode_utf8().unwrap().into_owned()))
            .collect();
        prop_assert_eq!(reparsed, pairs);
    }
}

#[cfg(feature = "encoding_rs")]
proptest! {
    #![proptest_config(config())]

    #[test]
    fn the_form_serializer_encodes_as_the_whatwg_serializer(pairs in collection::vec((text(), text()), 0..6), encoding in select(form_encodings())) {
        let mut body = String::new();
        Serializer::new(&mut body).encoding(encoding).extend_pairs(pairs.iter().map(|(name, value)| (name, value)));
        let encode = |text: &str| encoding.encode(text).0.into_owned();
        prop_assert_eq!(&body, &oracle::form_serialize(&pairs, encode));
        let reparsed: Vec<(Vec<u8>, Vec<u8>)> = form::parse(body.as_bytes())
            .map(|(name, value)| (name.decode().into_owned(), value.decode().into_owned()))
            .collect();
        let expected: Vec<(Vec<u8>, Vec<u8>)> = pairs.iter().map(|(name, value)| (encode(name), encode(value))).collect();
        prop_assert_eq!(reparsed, expected);
    }
}

#[cfg(feature = "rfc8187")]
proptest! {
    #![proptest_config(config())]

    #[test]
    fn extended_values_match_the_oracle_under_every_leniency(candidate in ext_value_candidate()) {
        for bits in 0..16 {
            let leniencies = leniencies(bits);
            let value = ExtValue::parse_with(candidate.as_str(), parse_options(leniencies)).ok();
            prop_assert_eq!(value.as_ref().map(ext_parts), oracle::ext_value(&candidate, leniencies), "{:?}", leniencies);
            if let Some(value) = value {
                prop_assert_eq!(ext_decodings(&value), oracle::decodings(Some(value.charset().as_str()), &value.octets()));
            }
        }
        for (options, bits) in [(ParseOptions::STRICT, 0), (ParseOptions::default(), 0), (ParseOptions::LENIENT, 15)] {
            let parsed = ExtValue::parse_with(candidate.as_str(), options).ok();
            prop_assert_eq!(parsed.as_ref().map(ext_parts), oracle::ext_value(&candidate, leniencies(bits)));
        }
        let owned = candidate.parse::<ExtValue>().ok();
        prop_assert_eq!(owned.as_ref().map(ext_parts), oracle::ext_value(&candidate, leniencies(0)));
    }

    #[test]
    fn prefer_takes_the_extended_value_that_decodes(plain in option::of(text()), ext in option::of(ext_value_candidate())) {
        prop_assert_eq!(
            rfc8187::prefer(plain.as_deref(), ext.as_deref()).map(Cow::into_owned),
            oracle::prefer(plain.as_deref(), ext.as_deref())
        );
    }

    #[test]
    fn extended_values_round_trip(text in text(), language in select(&[None, Some("en"), Some("de-CH-1996"), Some("x-private"), Some("i-klingon")][..])) {
        let tag = language.map(|language| rfc8187::Language::new(language).unwrap());
        let encoded = rfc8187::encode(&text, tag).to_string();
        let value = ExtValue::try_from(encoded.as_str()).unwrap();
        prop_assert_eq!(value.decode().unwrap(), text);
        prop_assert_eq!(value.language_raw(), language);
    }
}

#[cfg(feature = "rfc2231")]
proptest! {
    #![proptest_config(config())]

    #[test]
    fn continuations_assemble_in_any_order(text in text(), max in 0usize..40, seed in any::<u64>()) {
        let sections: Vec<(String, String)> = rfc2231::encode("name", &text, None, max)
            .unwrap()
            .map(|section| (section.name().to_string(), section.value().to_string()))
            .collect();
        let mut order: Vec<usize> = (0..sections.len()).collect();
        let mut state = seed;
        for k in (1..order.len()).rev() {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            order.swap(k, usize::try_from(state >> 33).unwrap_or(0) % (k + 1));
        }
        let mut assembler = Assembler::with_limits(Limits::new().with_max_sections(u32::MAX));
        for &k in &order {
            let (name, value) = &sections[k];
            assembler.push(name, value).unwrap();
        }
        let param = assembler.finish().next().unwrap().unwrap();
        prop_assert_eq!(param.decode().unwrap(), text);
    }

    #[test]
    fn assembly_matches_the_rfc_2231_oracle(
        params in rfc2231_params(),
        max_params in prop_oneof![3 => Just(1_000usize), 1 => 0..8usize],
        max_sections in prop_oneof![3 => Just(64u32), 1 => 0..5u32],
    ) {
        let params: Vec<(&str, &str)> = params.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
        prop_assert_eq!(assemble(&params, max_params, max_sections), oracle::assemble(&params, max_params, max_sections));
    }
}

#[cfg(all(feature = "encoding_rs", feature = "rfc2231"))]
proptest! {
    #![proptest_config(config())]

    #[test]
    fn any_charset_decoding_matches_encoding_rs(label in select(LABELS), text in text(), noise in collection::vec(any::<u8>(), 0..24), form in 0..4u8, at in 0usize..32) {
        let octets: Vec<u8> = match form {
            0 => noise,
            1 => Encoding::for_label(label.as_bytes()).map_or(noise, |encoding| encoding.encode(&text).0.into_owned()),
            2 => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
            _ => [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect(),
        };
        let expected = oracle::decodings(Some(label), &octets);
        let whole = format!("{label}''{}", escape_octets(&octets));
        if let Ok(value) = ExtValue::parse_with(whole.as_str(), ParseOptions::LENIENT) {
            prop_assert_eq!(&ext_decodings(&value), &expected);
        }
        let (head, tail) = octets.split_at(at.min(octets.len()));
        let (first, second) = (format!("{label}''{}", escape_octets(head)), escape_octets(tail));
        for params in [&[("t*", whole.as_str())][..], &[("t*1*", second.as_str()), ("T*0*", first.as_str())][..]] {
            let mut assembler = Assembler::new();
            for (name, value) in params {
                assembler.push(name, value).unwrap();
            }
            let param = assembler.finish().next().unwrap().unwrap();
            prop_assert_eq!(&param_decodings(&param), &expected);
        }
    }
}

#[test]
fn every_escape_normalizes_as_the_oracle_does() {
    let normalizers = [
        Normalizer::RFC3986,
        Normalizer::RFC3986.with_ascii_case(AsciiCase::Lower),
        Normalizer::RFC3986.with_decode_set(rfc3987::IUNRESERVED),
        Normalizer::RFC3986.with_decode_set(Set::ALL_ASCII.with_non_ascii(NonAscii::Keep)),
        rfc8141::NORMALIZER,
    ];
    for octet in 0..=255u8 {
        for follow in ["", "%A9", "%80%80", "x"] {
            for escape in [format!("%{octet:02X}"), format!("%{octet:02x}"), format!("%{:X}{:x}", octet >> 4, octet & 0xF)] {
                let text = format!("{escape}{follow}");
                let pct = Pct::new(&text).unwrap();
                for normalizer in &normalizers {
                    assert_eq!(pct.normalize_with(normalizer).as_str(), oracle::normalize(&text, normalizer), "{text}");
                }
            }
        }
    }
}

#[test]
fn every_code_point_meets_the_rfc_3987_ranges_of_the_oracle() {
    // Under Miri, every 251st code point and those around the ends of the ranges.
    let ends = [
        0x9F, 0xA0, 0x200D, 0x200E, 0x200F, 0x2010, 0x2029, 0x202A, 0x202E, 0x202F, 0xD7FF, 0xE000, 0xF8FF, 0xF900, 0xFDCF, 0xFDD0, 0xFDEF, 0xFDF0, 0xFFEF,
        0xFFF0, 0xFFFD, 0xFFFE, 0x1_0000, 0x1_FFFD, 0x1_FFFE, 0xD_FFFD, 0xD_FFFE, 0xE_0000, 0xE_0FFF, 0xE_1000, 0xE_FFFD, 0xE_FFFE, 0xF_0000, 0xF_FFFD,
        0xF_FFFE, 0x10_0000, 0x10_FFFD, 0x10_FFFE, 0x10_FFFF,
    ];
    let codes: Vec<u32> = if cfg!(miri) {
        (0..=0x10_FFFF).step_by(251).chain(ends).collect()
    } else {
        (0..=0x10_FFFF).collect()
    };
    for c in codes.into_iter().filter_map(char::from_u32) {
        assert_eq!(rfc3987::is_ucschar(c), oracle::is_ucschar(c), "{c:?}");
        assert_eq!(rfc3987::is_iprivate(c), oracle::is_iprivate(c), "{c:?}");
        assert_eq!(rfc3987::is_bidi_format(c), oracle::is_bidi_format(c), "{c:?}");
        for policy in [NonAscii::Escape, NonAscii::Ucschar, NonAscii::UcscharOrPrivate, NonAscii::Keep] {
            let set = Set::EMPTY.with_non_ascii(policy);
            assert_eq!(set.contains_char(c), oracle::member(&set, c), "{c:?} {policy:?}");
        }
    }
}
