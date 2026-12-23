//! WHATWG URL conformance: percent-encode after encoding in legacy charsets, the sets the URL parser and the setters
//! apply to each component, and the `application/x-www-form-urlencoded` parser and serializer.

use encoding_rs::Encoding;
use pct::{
    Encoder,
    form::{self, Serializer},
    whatwg,
};
use serde_json::Value;
use std::fs;

/// The JSON fixture `name`.
fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/corpus/wpt/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap()
}

/// The string at `key` of `case`.
fn text<'a>(case: &'a Value, key: &str) -> &'a str {
    case.get(key).and_then(Value::as_str).unwrap()
}

/// Whether the URL `href` has a special scheme (URL section 4.1).
fn is_special(href: &str) -> bool {
    ["ftp:", "file:", "http:", "https:", "ws:", "wss:"]
        .iter()
        .any(|scheme| href.starts_with(scheme))
}

/// The uppercase hex digit of `value`, below 16.
fn hex_digit(value: u8) -> char {
    char::from_digit(u32::from(value), 16).unwrap().to_ascii_uppercase()
}

/// `text` encoded by `encoder`.
fn encode(encoder: &Encoder, text: &str) -> String {
    encoder.encode(text).to_string()
}

#[test]
fn percent_encode_after_encoding_matches_every_charset() {
    let mut checked = 0;
    for case in fixture("percent-encoding.json").as_array().unwrap().iter().filter(|case| case.is_object()) {
        for (label, expected) in case["output"].as_object().unwrap() {
            let encoding = Encoding::for_label(label.as_bytes()).unwrap();
            let mut query = String::new();
            whatwg::encode_after_encoding(encoding, text(case, "input"), &whatwg::SPECIAL_QUERY, &mut query);
            assert_eq!(query, expected.as_str().unwrap(), "{label} {:?}", text(case, "input"));
            checked += 1;
        }
    }
    assert_eq!(checked, 18);
}

#[test]
fn parsed_components_are_fixed_points_of_their_sets() {
    let mut checked = 0;
    for case in fixture("urltestdata.json").as_array().unwrap().iter().filter(|case| case.get("href").is_some()) {
        let href = text(case, "href");
        let special = is_special(href);
        let pathname = text(case, "pathname");
        let path = if pathname.starts_with('/') || special {
            whatwg::PATH
        } else {
            whatwg::C0_CONTROL
        };
        let query = if special { whatwg::SPECIAL_QUERY } else { whatwg::QUERY };
        let components = [
            (path, pathname),
            (query, text(case, "search").strip_prefix('?').unwrap_or_default()),
            (whatwg::FRAGMENT, text(case, "hash").strip_prefix('#').unwrap_or_default()),
            (whatwg::USERINFO, text(case, "username")),
            (whatwg::USERINFO, text(case, "password")),
        ];
        for (encoder, component) in components {
            assert_eq!(encode(&encoder, component), component, "{href}");
        }
        if !special {
            assert_eq!(encode(&whatwg::C0_CONTROL, text(case, "hostname")), text(case, "hostname"), "{href}");
        }
        checked += 1;
    }
    assert!(checked > 600, "{checked}");
}

/// Whether the URL `href` can have a username and a password: it has a non-empty host and is not a `file` URL.
fn has_credentials(href: &str) -> bool {
    let Some((_, rest)) = href.split_once("://") else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    !href.starts_with("file:") && !host.is_empty()
}

#[test]
fn setters_encode_with_their_sets() {
    let tests = fixture("setters_tests.json");
    let mut checked = 0;
    for attribute in ["hash", "search", "username", "password"] {
        for case in tests[attribute].as_array().unwrap() {
            let (href, value) = (text(case, "href"), text(case, "new_value"));
            let Some(expected) = case["expected"].get(attribute).and_then(Value::as_str) else {
                continue;
            };
            let actual = match attribute {
                "username" | "password" if !has_credentials(href) => continue,
                "username" | "password" => encode(&whatwg::USERINFO, value),
                _ => {
                    let (prefix, encoder) = if attribute == "hash" {
                        ('#', whatwg::FRAGMENT)
                    } else {
                        ('?', if is_special(href) { whatwg::SPECIAL_QUERY } else { whatwg::QUERY })
                    };
                    let stripped: String = value
                        .strip_prefix(prefix)
                        .unwrap_or(value)
                        .chars()
                        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
                        .collect();
                    if value.is_empty() || stripped.is_empty() {
                        String::new()
                    } else {
                        format!("{prefix}{}", encode(&encoder, &stripped))
                    }
                }
            };
            assert_eq!(actual, expected, "{attribute} {href} {value:?}");
            checked += 1;
        }
    }
    assert!(checked > 50, "{checked}");
}

#[test]
fn urlencoded_bodies_split_and_decode_into_the_expected_pairs() {
    for case in fixture("urlencoded-parser.json").as_array().unwrap() {
        let input = text(case, "input");
        let parsed: Vec<(String, String)> = form::parse(input.as_bytes())
            .map(|(name, value)| (name.decode_utf8_lossy().into_owned(), value.decode_utf8_lossy().into_owned()))
            .collect();
        let expected: Vec<(String, String)> = case["output"]
            .as_array()
            .unwrap()
            .iter()
            .map(|pair| (pair[0].as_str().unwrap().to_owned(), pair[1].as_str().unwrap().to_owned()))
            .collect();
        assert_eq!(parsed, expected, "{input:?}");
    }
}

/// The pairs serialized.
fn serialize(pairs: &[(&str, &str)]) -> String {
    let mut body = String::new();
    Serializer::new(&mut body).extend_pairs(pairs.iter().copied());
    body
}

/// `input` parsed and serialized again.
fn round_trip(input: &str) -> String {
    let mut body = String::new();
    let pairs = form::parse(input.as_bytes()).map(|(name, value)| (name.decode_utf8_lossy(), value.decode_utf8_lossy()));
    Serializer::new(&mut body).extend_pairs(pairs);
    body
}

#[test]
fn pairs_serialize_with_plus_for_space_and_escapes_for_the_rest() {
    let cases: &[(&[(&str, &str)], &str)] = &[
        (&[("a", "b c")], "a=b+c"),
        (&[("a b", "c")], "a+b=c"),
        (&[("a", ""), ("a", ""), ("", "b"), ("", ""), ("", "")], "a=&a=&=b&=&="),
        (&[("", "b"), ("", "b")], "=b&=b"),
        (&[("", ""), ("", "")], "=&="),
        (&[("a", "b+c")], "a=b%2Bc"),
        (&[("a+b", "c")], "a%2Bb=c"),
        (&[("=", "a"), ("b", "=")], "%3D=a&b=%3D"),
        (&[("&", "a"), ("b", "&")], "%26=a&b=%26"),
        (&[("a", "*-._")], "a=*-._"),
        (&[("*-._", "c")], "*-._=c"),
        (&[("a", "b%c")], "a=b%25c"),
        (&[("a%b", "c")], "a%25b=c"),
        (&[("a", "b\0c")], "a=b%00c"),
        (&[("a\0b", "c")], "a%00b=c"),
        (&[("a", "b\u{1F4A9}c")], "a=b%F0%9F%92%A9c"),
        (&[("a\u{1F4A9}b", "c")], "a%F0%9F%92%A9b=c"),
        (&[("a\nb", "c\rd"), ("e\n\rf", "g\r\nh")], "a%0Ab=c%0Dd&e%0A%0Df=g%0D%0Ah"),
    ];
    for (pairs, expected) in cases {
        assert_eq!(serialize(pairs), *expected, "{pairs:?}");
    }
    let round_trips = [
        ("a=b&c=d&&e&&", "a=b&c=d&e="),
        ("a = b &a=b&c=d%20", "a+=+b+&a=b&c=d+"),
        ("a=&a=b", "a=&a=b"),
        ("b=%2sf%2a", "b=%252sf*"),
        ("b=%2%2af%2a", "b=%252*f*"),
        ("b=%%2a", "b=%25*"),
        ("id=0&value=%", "id=0&value=%25"),
        ("a=b,c", "a=b%2Cc"),
    ];
    for (input, expected) in round_trips {
        assert_eq!(round_trip(input), expected, "{input}");
    }
    for code_point in 0..=0xFFu32 {
        let c = char::from_u32(code_point).unwrap();
        let expected = match c {
            ' ' => "+".to_owned(),
            '*' | '-' | '.' | '_' | '0'..='9' | 'A'..='Z' | 'a'..='z' => c.to_string(),
            _ => c
                .to_string()
                .bytes()
                .flat_map(|octet| ['%', hex_digit(octet >> 4), hex_digit(octet & 0xF)])
                .collect(),
        };
        let one = c.to_string();
        assert_eq!(serialize(&[(&one, &one)]), format!("{expected}={expected}"), "U+{code_point:04X}");
    }
}
