//! The checks of the fuzz targets, compiled only with `--cfg pct_fuzzing`: each fast path against the oracle, the
//! scalar scanners or itself, panicking at the first difference. Not part of the API.

use crate::{
    Encoder,
    HexCase,
    NonAscii,
    Normalizer,
    Pct,
    Percent,
    Set,
    Space,
    decode,
    decode_lenient,
    form::{self, Serializer},
    oracle,
    rfc2231::{self, Assembler, Limits, Param},
    rfc3987,
    rfc8141,
    rfc8187::{self, DecodeError, ExtValue, KnownCharset, ParseOptions},
    rfc9651,
    scan::{
        Escapes,
        HighBytes,
        SMALL,
        ScanClass,
        backends::{
            check_split,
            count_stop_shorts,
            count_stops,
            decodes,
            encode_all,
            encode_shorts,
            encodes,
            find_stop_shorts,
            find_stops,
            members,
            scalar_decoded,
            scalar_members,
            validates,
        },
        mode::{Checked, Form, Lenient, Valid},
        room_for,
        scalar,
    },
};
use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::str;
#[cfg(feature = "encoding_rs")]
use encoding_rs::{BIG5, EUC_JP, EUC_KR, Encoding, GB18030, GBK, ISO_2022_JP, REPLACEMENT, SHIFT_JIS, UTF_8, UTF_16BE, WINDOWS_1252, X_USER_DEFINED};

/// Splits `data` into a control word, an options byte and the rest. The word is a class or a set, one bit per ASCII
/// byte, and the options byte picks the policies, so that any class meets any policies.
const fn control(data: &[u8]) -> (u128, u8, &[u8]) {
    let Some((word, rest)) = data.split_first_chunk::<16>() else {
        return (0, 0, data);
    };
    match rest.split_first() {
        Some((&options, rest)) => (u128::from_le_bytes(*word), options, rest),
        None => (u128::from_le_bytes(*word), 0, rest),
    }
}

/// The encoder of the set of the ASCII bytes whose bits `bits` has, with the policies `options` picks: the non-ASCII
/// policy in bits 0 and 1, the hex case in bit 2, the `%` policy in bits 3 and 4, and the space policy in bit 5.
fn encoder(bits: u128, options: u8) -> Encoder {
    let set = (0..128u8).filter(|&byte| bits >> byte & 1 != 0).fold(Set::EMPTY, Set::add);
    let non_ascii = match options & 3 {
        0 => NonAscii::Escape,
        1 => NonAscii::Ucschar,
        2 => NonAscii::UcscharOrPrivate,
        _ => NonAscii::Keep,
    };
    let case = if options >> 2 & 1 == 0 { HexCase::Upper } else { HexCase::Lower };
    let percent = match options >> 3 & 3 {
        0 => Percent::Escape,
        1 => Percent::KeepEscapes,
        _ => Percent::Keep,
    };
    let space = if options >> 5 & 1 == 0 { Space::FromSet } else { Space::Plus };
    set.with_non_ascii(non_ascii)
        .encoder()
        .with_hex_case(case)
        .with_percent(percent)
        .with_space(space)
}

/// Every scanner backend this CPU runs against the scalar scanners, on any bytes, any class and any policies: the
/// options byte says whether non-ASCII bytes pass (bit 0), the hex case (bit 1) and whether a space becomes `+` (bit 2).
pub fn scanners(data: &[u8]) {
    let (bits, options, hay) = control(data);
    let high = if options & 1 == 0 { HighBytes::Stop } else { HighBytes::Pass };
    let class = ScanClass::new(bits, high);
    let expected = scalar::find_stop(hay, &class);
    for (name, find_stop) in find_stops() {
        assert_eq!(find_stop(hay, &class), expected, "{name}");
    }
    if let Some(short) = hay.get(..hay.len().min(31)) {
        let expected = scalar::find_stop(short, &class);
        for (name, find_stop) in find_stop_shorts() {
            assert_eq!(find_stop(short, &class), expected, "{name}");
        }
        let expected = scalar::count_stops(short, &class);
        for (name, count) in count_stop_shorts() {
            assert_eq!(count(short, &class), expected, "{name}");
        }
    }
    let stops = scalar::count_stops(hay, &class);
    for (name, count) in count_stops() {
        assert_eq!(count(hay, &class), stops, "{name}");
    }
    let case = if options >> 1 & 1 == 0 { HexCase::Upper } else { HexCase::Lower };
    let escapes = Escapes::new(class, case, options >> 2 & 1 != 0);
    let expected = encode_all(scalar::encode, hay, &escapes, 64);
    // Every byte the escaping class stops at takes three bytes, but a space written as `+` takes one.
    let stopped = scalar::count_stops(hay, escapes.class());
    #[expect(clippy::naive_bytecount, reason = "a check of the fuzz targets, which takes no dependency")]
    let spaces = if escapes.short().1.plus {
        hay.iter().filter(|&&byte| byte == b' ').count()
    } else {
        0
    };
    assert_eq!(expected.len(), hay.len() + 2 * (stopped - spaces));
    for (name, encode) in encodes() {
        for room in [104, 137, 512] {
            assert_eq!(encode_all(encode, hay, &escapes, room), expected, "{name} {room}");
        }
    }
    if let Some(short) = hay.get(..hay.len().min(SMALL - 1)) {
        let expected = encode_all(scalar::encode, short, &escapes, 64);
        let copied = expected == short;
        for (name, encode_short) in encode_shorts() {
            let mut out = [0u8; room_for(4)];
            match encode_short(short, &escapes, &mut out) {
                None => assert!(copied, "{name} copied {short:?}"),
                Some(len) => assert!(!copied && out.get(..len) == Some(&expected[..]), "{name} {short:?}"),
            }
        }
    }
    let valid = scalar::validate(hay);
    for (name, validate) in validates() {
        assert_eq!(validate(hay), valid, "{name}");
    }
    let settled = scalar_members(hay, &class);
    for (name, members) in members() {
        assert!(!members(hay, &class) || settled, "{name}");
    }
    if valid.is_ok() {
        let expected = scalar_decoded(hay);
        for (name, decode) in decodes::<Valid>() {
            let mut out = Vec::new();
            assert_eq!(decode(hay, &mut out), None, "{name}");
            assert_eq!(out, expected, "{name}");
        }
    }
    // The one-pass modes, on any input: the strict fault, the WHATWG lenient output, and that of a form field.
    for (name, decode) in decodes::<Checked>() {
        let mut out = Vec::new();
        let fault = decode(hay, &mut out);
        assert_eq!(fault, valid.err(), "checked {name}");
    }
    let lenient = oracle::decode_lenient(hay);
    for (name, decode) in decodes::<Lenient>() {
        let mut out = Vec::new();
        assert_eq!(decode(hay, &mut out), None, "lenient {name}");
        assert_eq!(out, lenient, "lenient {name}");
    }
    let plus_as_space: Vec<u8> = hay.iter().map(|&byte| if byte == b'+' { b' ' } else { byte }).collect();
    let field = oracle::decode_lenient(&plus_as_space);
    for (name, decode) in decodes::<Form>() {
        let mut out = Vec::new();
        assert_eq!(decode(hay, &mut out), None, "form {name}");
        assert_eq!(out, field, "form {name}");
    }
    // The splitter of a form, against the one that reads a byte at a time.
    check_split(hay);
}

/// Validation, decoding, lenient decoding, normalization, encoding and the IRI mappings against the oracle and their
/// own inverses, on UTF-8 text, with any set and any policies.
pub fn strings(data: &[u8]) {
    let (bits, options, rest) = control(data);
    let lenient = oracle::decode_lenient(rest);
    assert_eq!(decode_lenient(rest).into_bytes(), lenient);
    let mut onto = Vec::new();
    decode_lenient(rest).decode_into(&mut onto);
    assert_eq!(onto, lenient);
    // Strict decoding in one pass: the error of validation, or the lenient output, which it equals on valid input.
    match scalar::validate(rest) {
        Ok(()) => assert_eq!(decode(rest).ok().as_deref(), Some(&lenient[..])),
        Err(at) => assert_eq!(decode(rest).map_err(|error| error.index()), Err(at)),
    }
    let Ok(text) = str::from_utf8(rest) else {
        return;
    };
    let encoder = encoder(bits, options);
    let set = *encoder.set();
    assert_eq!(
        Pct::new(text).map(|_| ()).map_err(|error| (error.kind(), error.index())),
        oracle::validate(text, None)
    );
    assert_eq!(
        Pct::new_in(text, &set).map(|_| ()).map_err(|error| (error.kind(), error.index())),
        oracle::validate(text, Some(&set))
    );
    let output = encoder.encode(text).to_string();
    assert_eq!(output, oracle::encode(text, &encoder));
    assert_eq!(format!("{}", encoder.encode(text)), output);
    assert_eq!(encoder.encoded_len(text), output.len());
    // In place: in a slice of the very length, in one a byte too short, and at the end of a string with little room.
    let mut slice = vec![0; output.len()];
    assert_eq!(encoder.encode_to_slice(text, &mut slice).ok(), Some(output.len()));
    assert_eq!(slice, output.as_bytes());
    if let Some((_, short)) = slice.split_first_mut() {
        assert!(encoder.encode_to_slice(text, short).is_err());
    }
    let mut onto = String::from("before");
    encoder.encode_into(text, &mut onto);
    assert_eq!(onto.strip_prefix("before"), Some(output.as_str()));
    let octets = encoder.encode_bytes(rest).to_string();
    assert_eq!(octets, oracle::encode_bytes(rest, &encoder));
    assert_eq!(format!("{}", encoder.encode_bytes(rest)), octets);
    if encoder.percent() == Percent::Escape && encoder.space() == Space::FromSet {
        assert_eq!(&*Pct::new_in(&output, &set).map(Pct::decode).unwrap_or_default(), rest);
    }
    let uri = rfc3987::to_uri(text);
    assert_eq!(oracle::decode_lenient(uri.as_bytes()), lenient);
    for encoded in [
        rfc8141::encode_nss(text),
        rfc8141::encode_r_component(text),
        rfc8141::encode_q_component(text),
        rfc8141::encode_q_param(text),
        rfc8141::encode_f_component(text),
    ] {
        let output = encoded.to_string();
        assert_eq!(encoded.encoded_len(), output.len());
        assert_eq!(&*Pct::new(&output).map(Pct::decode).unwrap_or_default(), rest);
    }
    let mut upper = String::from(text);
    rfc8141::uppercase_escapes(&mut upper);
    assert_eq!(upper.len(), text.len());
    let Ok(pct) = Pct::new(text) else {
        return;
    };
    assert_eq!(upper, pct.normalize_with(&rfc8141::NORMALIZER).as_str());
    assert_eq!(&*pct.decode(), &lenient[..]);
    assert_eq!(pct.decoded_len(), lenient.len());
    assert!(pct.decoded_bytes().eq(lenient.iter().copied()));
    let normalizer = Normalizer::RFC3986.with_decode_set(set);
    let normal = pct.normalize_with(&normalizer);
    assert_eq!(normal.as_str(), oracle::normalize(text, &normalizer));
    assert_eq!(normal.normalize_with(&normalizer).as_str(), normal.as_str());
    assert!(pct.eq_normalized_with(&normal, &normalizer));
    // Each IRI mapping, outside the query and in it, and beyond ASCII only.
    for (iri, query, beyond_ascii) in [
        (rfc3987::to_iri(pct), false, false),
        (rfc3987::to_iri_query(pct), true, false),
        (rfc3987::to_iri_beyond_ascii(pct), false, true),
        (rfc3987::to_iri_query_beyond_ascii(pct), true, true),
    ] {
        assert_eq!(iri.as_str(), oracle::to_iri(text, query, beyond_ascii), "{query} {beyond_ascii}");
        assert_eq!(&*iri.decode(), &lenient[..]);
    }
}

/// The encodings a form is serialized in: UTF-8, single-byte and multi-byte legacy encodings, a stateful one, and two
/// whose output encoding is UTF-8.
#[cfg(feature = "encoding_rs")]
fn form_encodings() -> [&'static Encoding; 12] {
    [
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

/// Form parsing against the WHATWG parser, form serializing against the WHATWG serializer and through parsing, and
/// Display Strings against RFC 9651, on any bytes. The first byte picks how the serializer starts and, with
/// `encoding_rs`, its encoding; its pairs are the lines of the text, split at the first tab.
pub fn text_formats(data: &[u8]) {
    let parsed: Vec<(Vec<u8>, Vec<u8>)> = form::parse(data)
        .map(|(name, value)| (name.decode().into_owned(), value.decode().into_owned()))
        .collect();
    assert_eq!(parsed, oracle::form_parse(data));
    let Ok(text) = str::from_utf8(data) else {
        return;
    };
    let parsed = rfc9651::parse_display_string(text)
        .ok()
        .map(|(decoded, rest)| (String::from(decoded), text.len() - rest.len()));
    assert_eq!(parsed, oracle::parse_display_string(text));
    let display = rfc9651::serialize_display_string(text).to_string();
    assert_eq!(display, oracle::serialize_display_string(text));
    assert_eq!(
        rfc9651::parse_display_string(&display).map(|(decoded, rest)| (String::from(decoded), rest.len())),
        Ok((String::from(text), 0))
    );
    let choice = data.first().copied().unwrap_or(0);
    let pairs: Vec<(&str, &str)> = text.split('\n').map(|line| line.split_once('\t').unwrap_or((line, ""))).collect();
    let (head, tail) = pairs.split_at(pairs.len() / 2);
    let prefix = if choice & 0x40 == 0 { "" } else { "a=b" };
    let mut body = String::from(prefix);
    let mut serializer = if choice & 0x80 == 0 {
        Serializer::new(&mut body)
    } else {
        Serializer::for_suffix(&mut body)
    };
    #[cfg(feature = "encoding_rs")]
    let encoding = form_encodings().get(usize::from(choice & 0x3F) % 12).copied().unwrap_or(UTF_8);
    #[cfg(feature = "encoding_rs")]
    serializer.encoding(encoding);
    for (name, value) in head {
        serializer.append_pair(name, value);
    }
    serializer.extend_pairs(tail.iter().copied());
    let written = serializer.finish();
    #[cfg(feature = "encoding_rs")]
    let encode = |text: &str| encoding.encode(text).0.into_owned();
    #[cfg(not(feature = "encoding_rs"))]
    let encode = |text: &str| text.as_bytes().to_vec();
    let separator = if choice & 0x80 == 0 && !prefix.is_empty() && !pairs.is_empty() {
        "&"
    } else {
        ""
    };
    let pairs_text = written.get(prefix.len() + separator.len()..).unwrap_or_default();
    assert_eq!(written.get(..prefix.len() + separator.len()), Some(&*format!("{prefix}{separator}")));
    assert_eq!(pairs_text, oracle::form_serialize(&pairs, encode));
    let reparsed: Vec<(Vec<u8>, Vec<u8>)> = form::parse(pairs_text)
        .map(|(name, value)| (name.decode().into_owned(), value.decode().into_owned()))
        .collect();
    let expected: Vec<(Vec<u8>, Vec<u8>)> = pairs.iter().map(|&(name, value)| (encode(name), encode(value))).collect();
    assert_eq!(reparsed, expected);
}

/// The parts of an extended value, as the oracle gives them.
fn ext_parts<S: AsRef<str>>(value: &ExtValue<S>) -> oracle::ExtParts {
    oracle::ExtParts {
        charset: String::from(value.charset().as_str()),
        language_raw: value.language_raw().map(String::from),
        language: value.language().map(|language| String::from(language.as_str())),
        octets: value.octets().into_owned(),
    }
}

/// The leniencies that bits 0 to 3 of `bits` turn on.
const fn leniencies(bits: u8) -> oracle::Leniencies {
    oracle::Leniencies {
        quoted: bits & 1 != 0,
        empty_charset: bits & 2 != 0,
        attribute_chars: bits & 4 != 0,
        malformed_language: bits & 8 != 0,
    }
}

/// The options with `leniencies` turned on, each through its setter.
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

/// A decoding as the oracle gives it.
fn decoded(result: Result<Cow<'_, str>, DecodeError>) -> oracle::Decoded {
    result.map(Cow::into_owned).map_err(|error| (error.kind(), error.index()))
}

/// Every decoding of the extended value `value`.
fn ext_decodings<S: AsRef<str>>(value: &ExtValue<S>) -> oracle::Decodings {
    oracle::Decodings {
        strict: decoded(value.decode()),
        lossy: decoded(value.decode_lossy()),
        known: [KnownCharset::Utf8, KnownCharset::UsAscii, KnownCharset::Iso8859_1].map(|charset| decoded(value.decode_as(charset))),
        #[cfg(feature = "encoding_rs")]
        any: decoded(value.decode_any_charset()),
    }
}

/// Every decoding of the RFC 2231 parameter `param`.
fn param_decodings(param: &Param<'_>) -> oracle::Decodings {
    oracle::Decodings {
        strict: decoded(param.decode()),
        lossy: decoded(param.decode_lossy()),
        known: [KnownCharset::Utf8, KnownCharset::UsAscii, KnownCharset::Iso8859_1].map(|charset| decoded(param.decode_as(charset))),
        #[cfg(feature = "encoding_rs")]
        any: decoded(param.decode_any_charset()),
    }
}

/// The parameter `param` as the oracle assembles it, or its error with the attribute in lower case.
fn assembled(param: Result<Param<'_>, rfc2231::ParamError<'_>>) -> Result<oracle::Assembled, oracle::Unassembled> {
    match param {
        Ok(param) => {
            assert_eq!(
                param_decodings(&param),
                oracle::decodings(param.charset().map(|charset| charset.as_str()), param.octets())
            );
            Ok(oracle::Assembled {
                attribute: String::from(param.attribute()),
                charset: param.charset().map(|charset| String::from(charset.as_str())),
                language: param.language_raw().map(String::from),
                octets: param.octets().to_vec(),
            })
        }
        Err(error) => Err((error.attribute().to_ascii_lowercase(), error.section(), error.kind())),
    }
}

/// The parameters `params` pushed in order to an assembler with the limits `max_params` and `max_sections`: whether
/// each push is taken, and the assembled parameters.
fn assemble(params: &[(&str, &str)], max_params: usize, max_sections: u32) -> oracle::Assembly {
    let mut assembler = Assembler::with_limits(Limits::new().with_max_params(max_params).with_max_sections(max_sections));
    let pushes = params.iter().map(|(name, value)| assembler.push(name, value).is_ok()).collect();
    (pushes, assembler.finish().map(assembled).collect())
}

/// Charset labels to decode through `encoding_rs`: names of the known charsets, one with `.` and `:` that only RFC 2231
/// takes, `ascii`, the UTF-16 labels, Windows code pages named as such and through ISO and TIS labels, other single-byte
/// and multi-byte encodings, a stateful one, labels of the replacement encoding, an unknown label and a blank one.
#[cfg(feature = "encoding_rs")]
const LABELS: [&str; 32] = [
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

/// `octets` as an extended value in the charset `label`, whole and split into two sections at `at`, decoded by an
/// extended value and by an RFC 2231 parameter against the oracle.
#[cfg(feature = "encoding_rs")]
fn any_charset(label: &str, octets: &[u8], at: usize) {
    let escaped = |octets: &[u8]| -> String {
        octets
            .iter()
            .map(|&octet| {
                if octet.is_ascii_alphanumeric() {
                    String::from(char::from(octet))
                } else {
                    format!("%{octet:02X}")
                }
            })
            .collect()
    };
    let expected = oracle::decodings(Some(label), octets);
    let whole = format!("{label}''{}", escaped(octets));
    if let Ok(value) = ExtValue::parse_with(whole.as_str(), ParseOptions::LENIENT) {
        assert_eq!(ext_decodings(&value), expected, "{whole}");
    }
    let (head, tail) = octets.split_at(at.min(octets.len()));
    let first = format!("{label}''{}", escaped(head));
    let second = escaped(tail);
    for params in [&[("t*", whole.as_str())][..], &[("t*1*", second.as_str()), ("t*0*", first.as_str())][..]] {
        let mut assembler = Assembler::new();
        for (name, value) in params {
            assert!(assembler.push(name, value).is_ok());
        }
        let param = assembler.finish().next().and_then(Result::ok);
        assert_eq!(
            param.map(|param| param_decodings(&param)),
            Some(oracle::decodings(Some(label), octets)),
            "{params:?}"
        );
    }
}

/// Extended values against the oracle under every combination of leniencies, through encoding and through `prefer`,
/// and decoded in every way; with `encoding_rs`, any octets decoded in any charset; and RFC 2231 assembly against the
/// oracle, under the default limits and those the options byte picks, in two orders and through encoding.
pub fn parameters(data: &[u8]) {
    let (word, options, rest) = control(data);
    #[cfg(feature = "encoding_rs")]
    {
        let label = LABELS.get(usize::from(options) % LABELS.len()).copied().unwrap_or_default();
        any_charset(label, rest, usize::try_from(word & 0xFFFF).unwrap_or(0));
    }
    let Ok(text) = str::from_utf8(rest) else {
        return;
    };
    for bits in 0..16 {
        let leniencies = leniencies(bits);
        let value = ExtValue::parse_with(text, parse_options(leniencies)).ok();
        assert_eq!(value.as_ref().map(ext_parts), oracle::ext_value(text, leniencies), "{leniencies:?}");
        if let Some(value) = value {
            assert_eq!(ext_decodings(&value), oracle::decodings(Some(value.charset().as_str()), &value.octets()));
        }
    }
    assert_eq!(
        ExtValue::parse_with(text, ParseOptions::LENIENT).ok().map(|value| ext_parts(&value)),
        oracle::ext_value(text, leniencies(15))
    );
    assert_eq!(
        rfc8187::prefer(Some("plain"), Some(text)).map(Cow::into_owned),
        oracle::prefer(Some("plain"), Some(text))
    );
    let encoded = rfc8187::encode(text, None).to_string();
    let value = ExtValue::try_from(encoded.as_str());
    assert_eq!(value.as_ref().ok().and_then(|value| value.decode().ok()).as_deref(), Some(text));
    let params: Vec<(&str, &str)> = text.split(';').filter_map(|param| param.split_once('=')).collect();
    assert_eq!(assemble(&params, 1_000, 64), oracle::assemble(&params, 1_000, 64));
    let (max_params, max_sections) = (usize::from(options & 7), u32::from(options >> 3 & 7));
    assert_eq!(assemble(&params, max_params, max_sections), oracle::assemble(&params, max_params, max_sections));
    let unordered = |order: &mut dyn Iterator<Item = &(&str, &str)>| {
        let mut assembler = Assembler::new();
        for (name, value) in order {
            let _ = assembler.push(name, value);
        }
        assembler
            .finish()
            .map(|param| {
                param
                    .map(|param| (String::from(param.attribute()), param.into_octets().into_owned()))
                    .map_err(|error| error.kind())
            })
            .collect::<Vec<_>>()
    };
    // Past the default limit of 1 000 parameters, which ones are kept depends on the order.
    if params.len() <= 1_000 {
        assert_eq!(unordered(&mut params.iter()), unordered(&mut params.iter().rev()));
    }
    let max = usize::try_from(word & 0xFF).unwrap_or(0);
    if let Ok(sections) = rfc2231::encode("name", text, None, max) {
        let written: Vec<(String, String)> = sections
            .map(|section| {
                let (name, value) = (section.name().to_string(), section.value().to_string());
                assert_eq!(section.to_string(), format!("{name}={value}"));
                assert_eq!(section.value().encoded_len(), value.len());
                let mut out = vec![0; value.len()];
                assert_eq!(section.value().encode_to_slice(&mut out), Ok(value.len()));
                assert_eq!(out, value.as_bytes());
                (name, value)
            })
            .collect();
        let mut assembler = Assembler::with_limits(Limits::new().with_max_params(usize::MAX).with_max_sections(u32::MAX));
        for (name, value) in written.iter().rev() {
            let _ = assembler.push(name, value);
        }
        let decoded = assembler
            .finish()
            .next()
            .and_then(Result::ok)
            .and_then(|param| param.decode().ok().map(String::from));
        assert_eq!(decoded.as_deref(), Some(text));
    }
}
