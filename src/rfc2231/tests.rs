//! Names, assembly and encoding of RFC 2231 parameters: grammar edge cases, order, gaps, repeats, limits and round trips.

use crate::{
    Pct,
    rfc2231::{Assembler, InvalidAttributeKind, Limits, ParamErrorKind, encode, parse_name},
    rfc8187::{DecodeErrorKind, KnownCharset, Language},
};
use std::{
    collections::HashSet,
    format,
    string::{String, ToString},
    vec::Vec,
};

/// The assembled parameters of `params`, each decoded or the kind of its error.
fn assemble(params: &[(&str, &str)]) -> Vec<(String, Result<String, ParamErrorKind>)> {
    let mut assembler = Assembler::new();
    for (name, value) in params {
        assembler.push(name, value).unwrap();
    }
    assembler
        .finish()
        .map(|param| match param {
            Ok(param) => (param.attribute().into(), Ok(param.decode().unwrap().into_owned())),
            Err(error) => (error.attribute().into(), Err(error.kind())),
        })
        .collect()
}

#[test]
fn names_follow_the_section_7_grammar() {
    let parts = |name| parse_name(name).map(|name| (name.attribute(), name.section(), name.is_extended()));
    assert_eq!(parts("title"), Some(("title", None, false)));
    assert_eq!(parts("title*"), Some(("title", None, true)));
    assert_eq!(parts("title*0"), Some(("title", Some(0), false)));
    assert_eq!(parts("title*10*"), Some(("title", Some(10), true)));
    assert_eq!(parts("t{x}*4294967295"), Some(("t{x}", Some(u32::MAX), false)));
    for bad in [
        "",
        "*",
        "title**",
        "title*01",
        "title*0x",
        "title*-1",
        "title*+1",
        "title*4294967296",
        "ti tle",
        "a'b*",
        "a%b",
        "a*0*1",
    ] {
        assert_eq!(parts(bad), None, "{bad:?}");
    }
}

#[test]
fn the_rfc_examples_assemble() {
    let params = [("URL*0", "ftp://"), ("URL*1", "cs.utk.edu/pub/moore/bulk-mailer/bulk-mailer.tar")];
    assert_eq!(
        assemble(&params),
        [("URL".into(), Ok("ftp://cs.utk.edu/pub/moore/bulk-mailer/bulk-mailer.tar".into()))]
    );
    let mut assembler = Assembler::new();
    assembler.push("title*", "us-ascii'en-us'This%20is%20%2A%2A%2Afun%2A%2A%2A").unwrap();
    let param = assembler.finish().next().unwrap().unwrap();
    assert_eq!(
        (param.charset().map(|charset| charset.as_str()), param.language_raw()),
        (Some("us-ascii"), Some("en-us"))
    );
    assert_eq!(param.language().map(|language| language.as_str()), Some("en-us"));
    assert_eq!(param.decode().unwrap(), "This is ***fun***");
    let mixed = [
        ("title*2", "isn't it!"),
        ("title*1*", "%2A%2A%2Afun%2A%2A%2A%20"),
        ("title*0*", "us-ascii'en'This%20is%20even%20more%20"),
    ];
    assert_eq!(assemble(&mixed), [("title".into(), Ok("This is even more ***fun*** isn't it!".into()))]);
}

#[test]
fn sections_need_section_0_and_stop_at_a_gap() {
    assert_eq!(assemble(&[("a*1", "x")]), [("a".into(), Err(ParamErrorKind::MissingFirstSection))]);
    assert_eq!(assemble(&[("a*0", "x"), ("a*2", "z")]), [("a".into(), Ok("x".into()))]);
    assert_eq!(assemble(&[("a*0", "x"), ("a*01", "z")]), [("a".into(), Ok("x".into()))]);
    assert_eq!(assemble(&[("a*0", "x"), ("a*0", "y")]), [("a".into(), Err(ParamErrorKind::RepeatedSection))]);
    assert_eq!(assemble(&[("a*0", "x"), ("a*2", "y"), ("a*2", "z")]), [("a".into(), Ok("x".into()))]);
    assert_eq!(assemble(&[("a*", "''x"), ("a*0", "y")]), [("a".into(), Err(ParamErrorKind::Ambiguous))]);
    assert_eq!(assemble(&[("a*", "''x"), ("a*5", "y")]), [("a".into(), Err(ParamErrorKind::Ambiguous))]);
    assert_eq!(assemble(&[("a*", "''x"), ("A*", "''y")]), [("a".into(), Err(ParamErrorKind::Ambiguous))]);
}

#[test]
fn octets_join_before_the_charset_decodes() {
    let split = [("name*1*", "%A4"), ("name*0*", "UTF-8''%C3")];
    assert_eq!(assemble(&split), [("name".into(), Ok("ä".into()))]);
    let latin1 = [("name*0*", "iso-8859-1''%E4"), ("name*1", "%E4")];
    assert_eq!(assemble(&latin1), [("name".into(), Ok("ä%E4".into()))]);
}

#[test]
fn malformed_extended_sections_are_errors() {
    let kind = |params: &[(&str, &str)]| assemble(params).into_iter().next().map(|(_, result)| result);
    assert_eq!(kind(&[("a*", "UTF-8'a")]), Some(Err(ParamErrorKind::MissingDelimiter)));
    assert_eq!(kind(&[("a*", "UTF 8''a")]), Some(Err(ParamErrorKind::InvalidCharset)));
    assert_eq!(kind(&[("a*", "''a%2")]), Some(Err(ParamErrorKind::InvalidEscape)));
    assert_eq!(kind(&[("a*0*", "''a"), ("a*1*", "b'c")]), Some(Err(ParamErrorKind::Disallowed)));
    assert_eq!(kind(&[("a*", "UTF-8''{a}")]), Some(Ok("{a}".into())));
    assert_eq!(kind(&[("a*", "ANSI_X3.4-1968''a")]), Some(Ok("a".into())));
    assert_eq!(kind(&[("a*", "ISO_8859-1:1987''%E4")]), Some(Ok("ä".into())));
    assert_eq!(kind(&[("a*", "ISO_646.irv:1991''a")]), Some(Ok("a".into())));
    assert_eq!(kind(&[("a*", "UTF-8'a;b'x")]), Some(Err(ParamErrorKind::Disallowed)));
}

#[test]
fn attributes_sort_and_compare_ignoring_case() {
    let params = [("b*", "UTF-8''2"), ("A*0", "1"), ("a*1", "1"), ("plain", "ignored")];
    assert_eq!(assemble(&params), [("A".into(), Ok("11".into())), ("b".into(), Ok("2".into()))]);
}

#[test]
fn limits_cap_parameters_and_sections() {
    let mut assembler = Assembler::with_limits(Limits::new().with_max_params(2).with_max_sections(1));
    assembler.push("a*0", "x").unwrap();
    assembler.push("a*1", "y").unwrap();
    assert_eq!(assembler.push("b*", "''z").map_err(|error| error.limit()), Err(2));
    assembler.push("ignored", "z").unwrap();
    assert_eq!(
        assembler.finish().next().map(|param| param.map_err(|error| error.kind())),
        Some(Err(ParamErrorKind::TooManySections))
    );
}

#[test]
fn encoding_refuses_what_an_assembler_would_not_take() {
    let refused = |attribute| encode(attribute, "é", None, 9).map(|_| ()).map_err(|error| (error.kind(), error.index()));
    assert_eq!(refused(""), Err((InvalidAttributeKind::Empty, 0)));
    assert_eq!(refused("a b"), Err((InvalidAttributeKind::Disallowed, 1)));
    assert_eq!(refused("a*"), Err((InvalidAttributeKind::Disallowed, 1)));
    assert_eq!(refused("Boundary"), Err((InvalidAttributeKind::PlainOnly, 0)));
    assert_eq!(refused("CHARSET"), Err((InvalidAttributeKind::PlainOnly, 0)));
    assert_eq!(refused("charsets"), Ok(()));
    assert_eq!(
        encode("charset", "x", None, 9).unwrap_err().to_string(),
        "`boundary` and `charset` keep their plain values at byte 0"
    );
}

#[test]
fn encoding_splits_between_characters_and_round_trips() {
    let de = Language::new("de").unwrap();
    assert_eq!(encode("t", "", Some(de), 0).unwrap().to_string(), "t*=UTF-8'de'");
    for max in [0, 1, 3, 5, 9, 12, 100] {
        for text in ["plain", "€uro 😀 ü", "%'\"; \r\n"] {
            let sections = encode("title", text, Some(de), max).unwrap();
            let mut assembler = Assembler::new();
            let rendered: Vec<(String, String)> = sections
                .map(|section| {
                    let (name, value) = (section.name().to_string(), section.value().to_string());
                    assert_eq!(format!("{name}={value}"), section.to_string());
                    (name, value)
                })
                .collect();
            for (name, value) in &rendered {
                assembler.push(name, value).unwrap();
            }
            let param = assembler.finish().next().unwrap().unwrap();
            assert_eq!(param.decode().unwrap(), text, "{max} {rendered:?}");
            assert_eq!(param.language_raw(), Some("de"));
            for (_, value) in rendered.iter().skip(1) {
                assert!(Pct::new(value).unwrap().decode_utf8().is_ok(), "{value}");
            }
        }
    }
}

#[test]
fn a_blank_charset_names_no_default_so_only_the_octets_remain() {
    let mut assembler = Assembler::new();
    assembler.push("a*", "''x%41").unwrap();
    let param = assembler.finish().next().unwrap().unwrap();
    assert_eq!(param.charset().map(|charset| charset.as_str()), Some(""));
    assert_eq!(param.decode().map_err(|error| error.kind()), Err(DecodeErrorKind::UnsupportedCharset));
    assert_eq!(param.octets(), b"xA");
    assert_eq!(param.decode_as(KnownCharset::UsAscii).unwrap(), "xA");
}

#[test]
fn boundary_and_charset_keep_their_plain_values() {
    let mut assembler = Assembler::new();
    for (name, value) in [("boundary*0", "b"), ("Boundary*", "UTF-8''c"), ("charset*", "UTF-8''utf-7"), ("charset*0", "x")] {
        assembler.push(name, value).unwrap();
    }
    assert_eq!(assembler.finish().count(), 0);
}

#[test]
fn names_and_parameters_compare_ignoring_ascii_case() {
    assert_eq!(parse_name("Title*1*"), parse_name("tITLE*1*"));
    let param = |name, value| {
        let mut assembler = Assembler::new();
        assembler.push(name, value).unwrap();
        assembler.finish().next().unwrap().unwrap()
    };
    assert_eq!(param("TITLE*", "utf-8'EN'a"), param("title*", "UTF-8'en'a"));
    assert_ne!(param("title*", "UTF-8'en'a"), param("title*", "UTF-8'en'b"));
    assert_ne!(param("title*", "UTF-8'en'a"), param("title*", "UTF-8''a"));
    let set: HashSet<_> = [param("TITLE*", "utf-8'EN'%61"), param("title*", "UTF-8'en'a"), param("title*", "UTF-8''a")].into();
    assert_eq!(set.len(), 2);
}
