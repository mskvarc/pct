//! RFC 8187 extended values in whole header fields, strict and lenient: Content-Disposition filenames in every charset,
//! quoting, delimiter and escape defect, `filename` beside `filename*`, and the examples of RFC 8187, RFC 8288 and
//! RFC 7616.

mod support;

use pct::rfc8187::{self, DecodeErrorKind, ExtValue, ParseErrorKind, ParseOptions};
use std::borrow::Cow;
use support::{params, unquote};

/// The `filename` a recipient takes from `field`: `filename*` parsed with `options` when it decodes, the plain
/// `filename` otherwise.
fn filename(field: &str, options: ParseOptions) -> Option<String> {
    let params = params(field);
    let plain = params
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("filename"))
        .map(|(_, value)| unquote(value));
    let ext = params
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("filename*"))
        .map(|(_, value)| value.as_str());
    ext.and_then(|ext| ExtValue::parse_with(ext, options).ok())
        .and_then(|value| value.decode().ok().map(Cow::into_owned))
        .or(plain)
}

/// Content-Disposition fields with an extended `filename*`, by name, and the filename under strict and lenient parsing.
const FIELDS: &[(&str, &str, Option<&str>, Option<&str>)] = &[
    (
        "attwithisofn2231iso",
        "attachment; filename*=iso-8859-1''foo-%E4.html",
        Some("foo-ä.html"),
        Some("foo-ä.html"),
    ),
    (
        "attwithfn2231utf8",
        "attachment; filename*=UTF-8''foo-%c3%a4-%e2%82%ac.html",
        Some("foo-ä-€.html"),
        Some("foo-ä-€.html"),
    ),
    ("attwithfn2231noc", "attachment; filename*=''foo-%c3%a4-%e2%82%ac.html", None, None),
    (
        "attwithfn2231utf8comp",
        "attachment; filename*=UTF-8''foo-a%cc%88.html",
        Some("foo-a\u{308}.html"),
        Some("foo-a\u{308}.html"),
    ),
    (
        "attwithfn2231utf8-bad",
        "attachment; filename*=iso-8859-1''foo-%c3%a4-%e2%82%ac.html",
        Some("foo-Ã¤-â\u{82}¬.html"),
        Some("foo-Ã¤-â\u{82}¬.html"),
    ),
    ("attwithfn2231iso-bad", "attachment; filename*=utf-8''foo-%E4.html", None, None),
    (
        "attwithfn2231ws2",
        "attachment; filename*= UTF-8''foo-%c3%a4.html",
        Some("foo-ä.html"),
        Some("foo-ä.html"),
    ),
    (
        "attwithfn2231ws3",
        "attachment; filename* =UTF-8''foo-%c3%a4.html",
        Some("foo-ä.html"),
        Some("foo-ä.html"),
    ),
    (
        "attwithfn2231quot",
        "attachment; filename*=\"UTF-8''foo-%c3%a4.html\"",
        None,
        Some("foo-ä.html"),
    ),
    ("attwithfn2231quot2", "attachment; filename*=\"foo%20bar.html\"", None, None),
    ("attwithfn2231singleqmissing", "attachment; filename*=UTF-8'foo-%c3%a4.html", None, None),
    ("attwithfn2231nbadpct1", "attachment; filename*=UTF-8''foo%", None, None),
    ("attwithfn2231nbadpct2", "attachment; filename*=UTF-8''f%oo.html", None, None),
    (
        "attwithfn2231dpct",
        "attachment; filename*=UTF-8''A-%2541.html",
        Some("A-%41.html"),
        Some("A-%41.html"),
    ),
    (
        "attwithfn2231abspathdisguised",
        "attachment; filename*=UTF-8''%5cfoo.html",
        Some("\\foo.html"),
        Some("\\foo.html"),
    ),
    (
        "attfnboth",
        "attachment; filename=\"foo-ae.html\"; filename*=UTF-8''foo-%c3%a4.html",
        Some("foo-ä.html"),
        Some("foo-ä.html"),
    ),
    (
        "attfnboth2",
        "attachment; filename*=UTF-8''foo-%c3%a4.html; filename=\"foo-ae.html\"",
        Some("foo-ä.html"),
        Some("foo-ä.html"),
    ),
    (
        "attfnboth3",
        "attachment; filename*0*=ISO-8859-15''euro-sign%3d%a4; filename*=ISO-8859-1''currency-sign%3d%a4",
        Some("currency-sign=¤"),
        Some("currency-sign=¤"),
    ),
    ("attwithasciifilename", "attachment; filename=\"foo.html\"", Some("foo.html"), Some("foo.html")),
];

#[test]
fn content_disposition_filenames_prefer_a_decodable_extended_value() {
    for &(name, field, strict, lenient) in FIELDS {
        assert_eq!(filename(field, ParseOptions::STRICT).as_deref(), strict, "{name} strict");
        assert_eq!(filename(field, ParseOptions::LENIENT).as_deref(), lenient, "{name} lenient");
    }
}

#[test]
fn refused_filenames_name_their_defect() {
    let refusal = |value: &str| ExtValue::parse(value).err().map(|rejected| (rejected.error().kind(), rejected.error().index()));
    assert_eq!(refusal("''foo-%c3%a4-%e2%82%ac.html"), Some((ParseErrorKind::EmptyCharset, 0)));
    assert_eq!(refusal("\"UTF-8''foo-%c3%a4.html\""), Some((ParseErrorKind::Quoted, 0)));
    assert_eq!(refusal("UTF-8'foo-%c3%a4.html"), Some((ParseErrorKind::MissingDelimiter, 21)));
    assert_eq!(refusal("UTF-8''foo%"), Some((ParseErrorKind::InvalidEscape, 10)));
    assert_eq!(refusal("UTF-8''f%oo.html"), Some((ParseErrorKind::InvalidEscape, 8)));
    let empty = ExtValue::parse_with("''foo-%c3%a4", ParseOptions::new().allow_empty_charset()).unwrap();
    assert_eq!(empty.decode().map_err(|error| error.kind()), Err(DecodeErrorKind::UnsupportedCharset));
    assert_eq!(&*empty.octets(), "foo-ä".as_bytes());
}

#[test]
fn the_rfc_examples_parse_and_decode() {
    let cases = [
        ("iso-8859-1'en'%A3%20rates", "£ rates"),
        ("UTF-8''%c2%a3%20and%20%e2%82%ac%20rates", "£ and € rates"),
        ("UTF-8'de'n%c3%a4chstes%20Kapitel", "nächstes Kapitel"),
        ("UTF-8''J%C3%A4s%C3%B8n%20Doe", "Jäsøn Doe"),
    ];
    for (value, text) in cases {
        assert_eq!(ExtValue::try_from(value).unwrap().decode().unwrap(), text, "{value}");
    }
    let link = "</TheBook/chapter2>; rel=\"previous\"; title*=UTF-8'de'letztes%20Kapitel";
    let title = params(link).into_iter().find(|(name, _)| name == "title*").map(|(_, value)| value).unwrap();
    assert_eq!(rfc8187::prefer(None, Some(&title)).as_deref(), Some("letztes Kapitel"));
}

#[test]
fn utf8_values_with_lowercase_charsets_parse_and_encode_back() {
    let cases = [
        ("ĄĄŽŽČČŠŠ", "utf-8''%C4%84%C4%84%C5%BD%C5%BD%C4%8C%C4%8C%C5%A0%C5%A0"),
        ("ÁÁÊÊÇÇÎÎ", "utf-8''%C3%81%C3%81%C3%8A%C3%8A%C3%87%C3%87%C3%8E%C3%8E"),
        ("数据统计.png", "utf-8''%E6%95%B0%E6%8D%AE%E7%BB%9F%E8%AE%A1.png"),
        ("not an ascii character: ä", "utf-8''not%20an%20ascii%20character%3A%20%C3%A4"),
        ("newline: \n nil: \0", "utf-8''newline%3A%20%0A%20nil%3A%20%00"),
    ];
    for (text, go) in cases {
        assert_eq!(ExtValue::try_from(go).unwrap().decode().unwrap(), text);
        assert_eq!(rfc8187::encode(text, None).to_string(), go.replacen("utf-8", "UTF-8", 1));
    }
}

#[test]
fn a_header_with_both_forms_prefers_the_one_that_decodes() {
    let cases = [
        ("attachment; filename=a.txt; filename*=utf-8''%C3%A4.txt", "filename", "ä.txt"),
        ("attachment; filename*=utf-8''b.txt; filename=a.txt", "filename", "b.txt"),
        ("text; title=plain; title*=x-unknown''z", "title", "plain"),
        ("text; title=plain; title*=UTF-8''%FF", "title", "plain"),
    ];
    for (field, attribute, expected) in cases {
        let params = params(field);
        let get = |name: &str| params.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str());
        assert_eq!(
            rfc8187::prefer(get(attribute), get(&format!("{attribute}*"))).as_deref(),
            Some(expected),
            "{field}"
        );
    }
}
