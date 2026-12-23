//! RFC 2231 parameters assembled from whole header fields: continuations in and out of order, gaps, missing and
//! repeated sections, extended and plain sections mixed, and the examples of RFC 2231.

mod support;

use pct::{
    rfc2231::{Assembler, ParamErrorKind},
    rfc8187::DecodeErrorKind,
};
use support::{params, unquote};

/// Each extended attribute of `field` assembled: decoded, or the kind of its error.
fn assembled(field: &str) -> Vec<(String, Result<String, ParamErrorKind>)> {
    let params = params(field);
    let unquoted: Vec<(&str, String)> = params.iter().map(|(name, value)| (name.as_str(), unquote(value))).collect();
    let mut assembler = Assembler::new();
    for (name, value) in &unquoted {
        assembler.push(name, value).unwrap();
    }
    assembler
        .finish()
        .map(|param| match param {
            Ok(param) => (param.attribute().to_owned(), Ok(param.decode().unwrap().into_owned())),
            Err(error) => (error.attribute().to_owned(), Err(error.kind())),
        })
        .collect()
}

/// `(attribute, value)` decoded.
fn ok(attribute: &str, value: &str) -> (String, Result<String, ParamErrorKind>) {
    (attribute.to_owned(), Ok(value.to_owned()))
}

#[test]
fn content_disposition_continuations_assemble() {
    let cases = [
        (
            "attfncont",
            "attachment; filename*0=\"foo.\"; filename*1=\"html\"",
            vec![ok("filename", "foo.html")],
        ),
        (
            "attfncontqs",
            "attachment; filename*0=\"foo\"; filename*1=\"\\b\\a\\r.html\"",
            vec![ok("filename", "foobar.html")],
        ),
        (
            "attfncontenc",
            "attachment; filename*0*=UTF-8''foo-%c3%a4; filename*1=\".html\"",
            vec![ok("filename", "foo-ä.html")],
        ),
        (
            "attfncontlz",
            "attachment; filename*0=\"foo\"; filename*01=\"bar\"",
            vec![ok("filename", "foo")],
        ),
        ("attfncontnc", "attachment; filename*0=\"foo\"; filename*2=\"bar\"", vec![ok("filename", "foo")]),
        (
            "attfnconts1",
            "attachment; filename*1=\"foo.\"; filename*2=\"html\"",
            vec![("filename".to_owned(), Err(ParamErrorKind::MissingFirstSection))],
        ),
        (
            "attfncontord",
            "attachment; filename*1=\"bar\"; filename*0=\"foo\"",
            vec![ok("filename", "foobar")],
        ),
        (
            "attfnboth3",
            "attachment; filename*0*=ISO-8859-15''euro-sign%3d%a4; filename*=ISO-8859-1''currency-sign%3d%a4",
            vec![("filename".to_owned(), Err(ParamErrorKind::Ambiguous))],
        ),
    ];
    for (name, field, expected) in cases {
        assert_eq!(assembled(field), expected, "{name}");
    }
}

#[test]
fn continuations_in_media_types_assemble_into_whole_values() {
    let cases = [
        (
            "application/x-stuff; title*=us-ascii'en-us'This%20is%20%2A%2A%2Afun%2A%2A%2A",
            vec![ok("title", "This is ***fun***")],
        ),
        (
            "message/external-body; access-type=URL; URL*0=\"ftp://\"; URL*1=\"cs.utk.edu/pub/moore/bulk-mailer/bulk-mailer.tar\"",
            vec![ok("URL", "ftp://cs.utk.edu/pub/moore/bulk-mailer/bulk-mailer.tar")],
        ),
        (
            "application/x-stuff; title*0*=us-ascii'en'This%20is%20even%20more%20; title*1*=%2A%2A%2Afun%2A%2A%2A%20; title*2=\"isn't it!\"",
            vec![ok("title", "This is even more ***fun*** isn't it!")],
        ),
        ("multipart/form-data; boundary=a; boundary*0=\"b\"", vec![]),
        ("text; charset*0=\"utf-7\"", vec![]),
        ("text; charset=utf-8; charset*=utf-8''utf-7", vec![]),
    ];
    for (field, expected) in cases {
        assert_eq!(assembled(field), expected, "{field}");
    }
}

#[test]
fn mixed_extended_and_plain_sections_assemble() {
    let cases = [
        // Section 7 allows only `attribute-char` and escapes in an extended section, so its raw space is refused.
        (
            "application/x-foo; name*0*=\"us-ascii'en-us'My\"; name*1=\" Document\"; name*2*=\" For You\"",
            vec![("name".to_owned(), Err(ParamErrorKind::Disallowed))],
        ),
        (
            "application/x-foo; name*0*=\"us-ascii'en-us'My\"; name*1=\" Document\"; name*2*=\"%20For%20You\"",
            vec![ok("name", "My Document For You")],
        ),
        (
            "application/x-foo; name*0=\"us-ascii'en-us'My\"; name*1=\" Document\"; name*2=\" For You\"",
            vec![ok("name", "us-ascii'en-us'My Document For You")],
        ),
        (
            "application/x-foo; filename*0=\"''This%20is%20even%20more%20\"; filename*1*=\"%2A%2A%2Afun%2A%2A%2A%20\"; filename*2=\"is it not.pdf\"",
            vec![ok("filename", "''This%20is%20even%20more%20***fun*** is it not.pdf")],
        ),
        (
            "application/x-foo; name*0*=\"us-ascii'en-us'My\"; name*1*=\"%2\"",
            vec![("name".to_owned(), Err(ParamErrorKind::InvalidEscape))],
        ),
    ];
    for (field, expected) in cases {
        assert_eq!(assembled(field), expected, "{field}");
    }
}

#[test]
fn an_unknown_charset_keeps_its_octets() {
    let mut assembler = Assembler::new();
    assembler.push("micalg*", "ansi-x3.4-1968''pgp-md5").unwrap();
    let param = assembler.finish().next().unwrap().unwrap();
    assert_eq!(param.charset().map(|charset| charset.as_str()), Some("ansi-x3.4-1968"));
    assert_eq!(param.decode().map_err(|error| error.kind()), Err(DecodeErrorKind::UnsupportedCharset));
    assert_eq!(param.octets(), b"pgp-md5");
}

#[test]
fn boundary_and_charset_are_never_continued() {
    let fields = [
        "multipart/mixed; boundary=a; boundary*=UTF-8''b",
        "text/plain; charset*=ansi-x3.4-1968''us-ascii",
    ];
    for field in fields {
        assert_eq!(assembled(field), [], "{field}");
    }
}
