//! Parsing, decoding and encoding of extended values, against the examples of RFC 8187, RFC 8288 and RFC 7616.

use crate::rfc8187::{DecodeErrorKind, ExtValue, KnownCharset, Language, ParseErrorKind, ParseOptions, encode, prefer};
use std::{
    borrow::Cow,
    collections::HashSet,
    ptr,
    string::{String, ToString},
    sync::Arc,
};

/// The kind and offset of the error `text` is refused with under `options`.
fn refusal(text: &str, options: ParseOptions) -> Option<(ParseErrorKind, usize)> {
    ExtValue::parse_with(text, options)
        .err()
        .map(|rejected| (rejected.error().kind(), rejected.error().index()))
}

/// The charset, the language as written and the encoded value of `value`.
fn parts<S: AsRef<str>>(value: &ExtValue<S>) -> (&str, Option<&str>, &str) {
    (value.charset().as_str(), value.language_raw(), value.value().as_str())
}

#[test]
fn the_examples_of_the_specifications_decode() {
    let cases = [
        ("iso-8859-1'en'%A3%20rates", Some("en"), "£ rates"),
        ("UTF-8''%c2%a3%20and%20%e2%82%ac%20rates", None, "£ and € rates"),
        ("UTF-8'de'n%c3%a4chstes%20Kapitel", Some("de"), "nächstes Kapitel"),
        ("UTF-8''J%C3%A4s%C3%B8n%20Doe", None, "Jäsøn Doe"),
    ];
    for (text, language, decoded) in cases {
        let value = ExtValue::try_from(text).unwrap();
        assert_eq!(value.language_raw(), language, "{text}");
        assert_eq!(value.language().map(|language| language.as_str()), language, "{text}");
        assert_eq!(value.decode().unwrap(), decoded, "{text}");
        assert_eq!(value.as_str(), text);
    }
}

#[test]
fn the_value_splits_at_the_first_two_apostrophes() {
    assert_eq!(refusal("UTF-8''a'b", ParseOptions::STRICT), Some((ParseErrorKind::Disallowed, 8)));
    assert_eq!(refusal("UTF-8'a", ParseOptions::STRICT), Some((ParseErrorKind::MissingDelimiter, 7)));
    assert_eq!(refusal("abc", ParseOptions::STRICT), Some((ParseErrorKind::MissingDelimiter, 3)));
    let value = ExtValue::try_from("x%y''a").unwrap();
    assert_eq!(value.charset().as_str(), "x%y");
    assert_eq!(value.decode().map_err(|error| error.kind()), Err(DecodeErrorKind::UnsupportedCharset));
    assert_eq!(&*value.octets(), b"a");
}

#[test]
fn charsets_are_checked_and_matched_ignoring_case() {
    assert_eq!(refusal("''a", ParseOptions::STRICT), Some((ParseErrorKind::EmptyCharset, 0)));
    assert_eq!(refusal("UTF 8''a", ParseOptions::STRICT), Some((ParseErrorKind::InvalidCharset, 3)));
    assert_eq!(refusal("ütf''a", ParseOptions::STRICT), Some((ParseErrorKind::InvalidCharset, 0)));
    assert_eq!(ExtValue::try_from("uTf-8''a").unwrap().charset().known(), Some(KnownCharset::Utf8));
}

#[test]
fn languages_are_well_formed_tags_located_in_the_whole_value() {
    assert_eq!(refusal("UTF-8'en_US'a", ParseOptions::STRICT), Some((ParseErrorKind::InvalidLanguage, 8)));
    let lenient = ExtValue::parse_with("UTF-8'en_US'a", ParseOptions::new().allow_malformed_language()).unwrap();
    assert_eq!((lenient.language_raw(), lenient.language().is_none()), (Some("en_US"), true));
    let private = ExtValue::try_from("UTF-8'x-private'a").unwrap();
    assert_eq!(private.language().map(|language| language.as_str()), Some("x-private"));
    assert_eq!(private.language(), Language::new("X-Private").ok());
    assert_eq!(ExtValue::try_from("UTF-8'i-klingon'a").unwrap().language_raw(), Some("i-klingon"));
}

#[test]
fn value_characters_are_attr_chars_and_escapes() {
    for (text, at) in [
        ("UTF-8''a b", 8),
        ("UTF-8''a\"", 8),
        ("UTF-8''a;", 8),
        ("UTF-8''a,", 8),
        ("UTF-8''a=", 8),
        ("UTF-8''{", 7),
        ("UTF-8''é", 7),
    ] {
        assert_eq!(refusal(text, ParseOptions::STRICT), Some((ParseErrorKind::Disallowed, at)), "{text}");
    }
    for (text, at) in [("UTF-8''%", 7), ("UTF-8''a%4", 8), ("UTF-8''%zz", 7)] {
        assert_eq!(refusal(text, ParseOptions::STRICT), Some((ParseErrorKind::InvalidEscape, at)), "{text}");
    }
    let braces = ExtValue::parse_with("UTF-8''{a}", ParseOptions::new().allow_rfc2231_attribute_chars()).unwrap();
    assert_eq!(braces.decode().unwrap(), "{a}");
    assert_eq!(ExtValue::try_from("UTF-8''!#$&+-.^_`|~").unwrap().decode().unwrap(), "!#$&+-.^_`|~");
}

#[test]
fn quoted_values_need_their_option_and_both_quotes() {
    assert_eq!(refusal("\"UTF-8''a\"", ParseOptions::STRICT), Some((ParseErrorKind::Quoted, 0)));
    assert_eq!(refusal("\"UTF-8''a", ParseOptions::LENIENT), Some((ParseErrorKind::UnterminatedQuote, 9)));
    assert_eq!(refusal("\"", ParseOptions::LENIENT), Some((ParseErrorKind::UnterminatedQuote, 1)));
    assert_eq!(refusal("\"UTF-8''a b\"", ParseOptions::LENIENT), Some((ParseErrorKind::Disallowed, 9)));
    let quoted = ExtValue::parse_with("\"UTF-8'en'a%20b\"", ParseOptions::new().allow_quoted()).unwrap();
    assert_eq!(
        (quoted.charset().as_str(), quoted.language_raw(), quoted.value().as_str()),
        ("UTF-8", Some("en"), "a%20b")
    );
}

#[test]
fn decoding_is_strict_unless_asked_otherwise() {
    let bad = ExtValue::try_from("UTF-8''a%C0%AFb").unwrap();
    assert_eq!(
        bad.decode().map_err(|error| (error.kind(), error.index())),
        Err((DecodeErrorKind::InvalidUtf8, 1))
    );
    assert_eq!(bad.decode_lossy().unwrap(), "a\u{FFFD}\u{FFFD}b");
    let ascii = ExtValue::try_from("us-ascii''a%80").unwrap();
    assert_eq!(
        ascii.decode().map_err(|error| (error.kind(), error.index())),
        Err((DecodeErrorKind::NonAscii, 1))
    );
    assert_eq!(ExtValue::try_from("iso-8859-1''%80").unwrap().decode().unwrap(), "\u{80}");
    assert!(matches!(ExtValue::try_from("UTF-8''plain").unwrap().decode(), Ok(Cow::Borrowed("plain"))));
    let mut out = [0u8; 4];
    assert_eq!(ExtValue::try_from("UTF-8''%41b").unwrap().decode_to_slice(&mut out), Ok(2));
    assert!(ExtValue::try_from("UTF-8''abcde").unwrap().decode_to_slice(&mut out).is_err());
}

#[test]
fn values_compare_by_charset_and_language_ignoring_case_and_by_octets() {
    let value = |text| ExtValue::parse_with(String::from(text), ParseOptions::LENIENT).unwrap();
    let borrowed = ExtValue::try_from("UTF-8'en'%41b").unwrap();
    assert_eq!(value("utf-8'EN'Ab"), borrowed);
    assert_eq!(value(r#""UTF-8'en'A%62""#), borrowed);
    assert_ne!(value("UTF-8''Ab"), borrowed);
    assert_ne!(value("ISO-8859-1'en'Ab"), borrowed);
    assert_ne!(value("UTF-8'en'ab"), borrowed);
    let set: HashSet<_> = [value("utf-8'EN'Ab"), value("UTF-8'en'%41%62"), value("UTF-8''Ab")].into();
    assert_eq!(set.len(), 2);
}

#[test]
fn an_empty_charset_decodes_in_the_charset_the_caller_chooses() {
    let value = ExtValue::parse_with("''%A3", ParseOptions::new().allow_empty_charset()).unwrap();
    assert_eq!(value.decode().map_err(|error| error.kind()), Err(DecodeErrorKind::UnsupportedCharset));
    assert_eq!(value.decode_as(KnownCharset::Iso8859_1).unwrap(), "£");
    assert_eq!(
        value.decode_as(KnownCharset::Utf8).map_err(|error| error.kind()),
        Err(DecodeErrorKind::InvalidUtf8)
    );
}

#[test]
fn owned_values_parse_and_give_back_refused_input() {
    let owned: ExtValue = "UTF-8''a".parse().unwrap();
    assert_eq!(owned.into_inner(), "UTF-8''a");
    let rejected = ExtValue::try_from(String::from("nope")).unwrap_err();
    assert_eq!(rejected.input(), "nope");
    assert_eq!(rejected.to_string(), "missing `'` at byte 4");
    assert_eq!(std::format!("{:?}", ExtValue::try_from("UTF-8''a").unwrap()), "\"UTF-8''a\"");
}

#[test]
fn values_change_storage_keeping_their_parts() {
    let expected = ("UTF-8", Some("en"), "a%20b");
    let field = String::from("\"UTF-8'en'a%20b\"");
    let borrowed = ExtValue::parse_with(Cow::Borrowed(field.as_str()), ParseOptions::new().allow_quoted()).unwrap();
    assert!(ptr::eq(borrowed.as_borrowed().into_inner(), field.as_str()));
    let shared: ExtValue<Arc<str>> = borrowed.as_borrowed().into_storage();
    let owned: ExtValue = borrowed.into_owned();
    drop(field);
    assert_eq!((parts(&shared), parts(&owned)), (expected, expected));
    let copied: ExtValue = shared.as_borrowed().into_owned();
    assert_eq!(parts(&copied), expected);
    let text = String::from("UTF-8''a");
    let address = text.as_ptr();
    let moved = ExtValue::parse(Cow::<str>::Owned(text)).unwrap().into_owned().into_inner();
    assert_eq!((moved.as_str(), moved.as_ptr()), ("UTF-8''a", address));
}

#[test]
fn encoding_round_trips_through_parsing() {
    let de = Language::new("de-CH").unwrap();
    for text in ["", "a", "naïve file.txt", "\u{0}\u{7F}%'\"\r\n;,=", "😀🦀", "{}"] {
        for language in [None, Some(de)] {
            let encoded = encode(text, language).to_string();
            let value = ExtValue::try_from(encoded.as_str()).unwrap();
            assert_eq!(value.decode().unwrap(), text, "{encoded}");
            assert_eq!(value.language_raw(), language.map(|language| language.as_str()));
        }
    }
}

#[test]
fn the_extended_value_wins_when_it_decodes() {
    assert_eq!(prefer(Some("a"), Some("UTF-8''b")).as_deref(), Some("b"));
    assert_eq!(prefer(Some("a"), Some("UTF-8''%FF")).as_deref(), Some("a"));
    assert_eq!(prefer(Some("a"), Some("\"UTF-8''b\"")).as_deref(), Some("a"));
    assert_eq!(prefer(Some("a"), None).as_deref(), Some("a"));
    assert_eq!(prefer(None, None), None);
}

#[test]
fn a_lenient_language_still_holds_only_value_characters() {
    // The error is at the first character the leniency refuses, not at the first defect of the tag.
    for (text, at) in [
        ("UTF-8'a;b'c", 7),
        ("UTF-8'é'a", 6),
        ("UTF-8'a b'c", 7),
        ("UTF-8'a\"'c", 7),
        ("UTF-8'en_U;S'a", 10),
    ] {
        assert_eq!(refusal(text, ParseOptions::LENIENT), Some((ParseErrorKind::InvalidLanguage, at)), "{text}");
    }
    let kept = ExtValue::parse_with("UTF-8'en_US.x'a", ParseOptions::LENIENT).unwrap();
    assert_eq!(kept.language_raw(), Some("en_US.x"));
}

#[cfg(feature = "encoding_rs")]
#[test]
fn other_charsets_decode_as_the_charset_they_name() {
    let decoded = |text: &str| {
        ExtValue::try_from(text)
            .unwrap()
            .decode_any_charset()
            .map(Cow::into_owned)
            .map_err(|error| error.kind())
    };
    assert_eq!(decoded("iso-8859-9''%80%DD"), Ok(String::from("\u{80}İ")));
    assert_eq!(decoded("iso8859-1''%80%E9"), Ok(String::from("\u{80}é")));
    assert_eq!(decoded("tis-620''%A1%9F"), Ok(String::from("ก\u{9F}")));
    assert_eq!(decoded("windows-1254''%80"), Ok(String::from("€")));
    assert_eq!(decoded("cp1252''%80"), Ok(String::from("€")));
    assert_eq!(decoded("iso-8859-2''%A1"), Ok(String::from("Ą")));
    assert_eq!(decoded("shift_jis''%82%A0"), Ok(String::from("あ")));
    assert_eq!(decoded("shift_jis''a%82"), Err(DecodeErrorKind::Malformed));
    assert_eq!(decoded("x-unknown''a"), Err(DecodeErrorKind::UnsupportedCharset));
    assert_eq!(decoded("ISO-2022-KR''a"), Err(DecodeErrorKind::UnsupportedCharset));
    assert_eq!(decoded("hz-gb-2312''"), Err(DecodeErrorKind::UnsupportedCharset));
    assert_eq!(decoded("iso-8859-1''%80"), Ok(String::from("\u{80}")));
    assert_eq!(decoded("ascii''%E9"), Err(DecodeErrorKind::NonAscii));
}

#[cfg(feature = "encoding_rs")]
#[test]
fn utf16_and_ucs2_are_big_endian_unless_a_byte_order_mark_says_otherwise() {
    let decoded = |text: &str| {
        ExtValue::try_from(text)
            .unwrap()
            .decode_any_charset()
            .map(Cow::into_owned)
            .map_err(|error| (error.kind(), error.index()))
    };
    assert_eq!(decoded("UTF-16''%00%41%00%E9"), Ok(String::from("Aé")));
    assert_eq!(decoded("utf-16''%FE%FF%00%41"), Ok(String::from("A")));
    assert_eq!(decoded("UTF-16''%FF%FE%41%00"), Ok(String::from("A")));
    assert_eq!(decoded("UTF-16''"), Ok(String::new()));
    // Under an explicit byte order, U+FEFF is a character (RFC 2781 section 3.3).
    assert_eq!(decoded("UTF-16BE''%FE%FF%00%41"), Ok(String::from("\u{FEFF}A")));
    // The index counts the byte order mark.
    assert_eq!(decoded("UTF-16''%FE%FF%00"), Err((DecodeErrorKind::Malformed, 2)));
    // ISO-10646-UCS-2 is in network byte order, with no byte order mark (the IANA registry).
    assert_eq!(decoded("ISO-10646-UCS-2''%00%41%00%E9"), Ok(String::from("Aé")));
    assert_eq!(decoded("csUnicode''%00%41"), Ok(String::from("A")));
    assert_eq!(decoded("iso-10646-ucs-2''%FE%FF%00%41"), Ok(String::from("\u{FEFF}A")));
}
