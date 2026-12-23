//! RFC 9651 Display Strings: the conformance cases, whose header lines join with `, `, and agreement with `sfv`.

use pct::rfc9651;
use serde_json::Value;
use sfv::{BareItem, Item, ItemSerializer, Parser, RefBareItem};
use std::fs;

#[test]
fn display_string_conformance_cases_pass() {
    let path = format!("{}/tests/corpus/sf/display-string.json", env!("CARGO_MANIFEST_DIR"));
    let cases: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let mut checked = 0;
    for case in cases.as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let lines: Vec<&str> = case["raw"].as_array().unwrap().iter().map(|line| line.as_str().unwrap()).collect();
        let raw = lines.join(", ");
        let parsed = rfc9651::parse_display_string(&raw);
        if case.get("must_fail").and_then(Value::as_bool) == Some(true) {
            assert!(parsed.is_err() || parsed.as_ref().is_ok_and(|(_, rest)| !rest.is_empty()), "{name}");
        } else {
            let expected = case["expected"][0]["value"].as_str().unwrap();
            let (text, rest) = parsed.unwrap();
            assert_eq!((&*text, rest), (expected, ""), "{name}");
            let canonical = case.get("canonical").and_then(|canonical| canonical[0].as_str()).unwrap_or(&raw);
            assert_eq!(rfc9651::serialize_display_string(&text).to_string(), canonical, "{name}");
        }
        checked += 1;
    }
    assert_eq!(checked, 27);
}

/// `sfv`'s parse of `input` as an item that is a Display String with no parameters.
fn sfv_parse(input: &str) -> Option<String> {
    match Parser::new(input).parse::<Item>() {
        Ok(Item {
            bare_item: BareItem::DisplayString(text),
            params,
        }) if params.is_empty() => Some(text),
        Ok(_) | Err(_) => None,
    }
}

#[test]
fn parsing_and_serializing_agree_with_sfv() {
    let pool = ['a', ' ', '%', '"', '\\', '\t', '\u{7F}', 'é', '€', '😀', '2', 'f', 'F', '\0'];
    let mut state = 0x2545_f491_u64;
    // A step of the generator for each length and each character, its high bits alone, so that no two draws share bits.
    let mut next = |below: usize| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(state >> 33).unwrap() % below
    };
    for _ in 0..20_000 {
        let len = next(16);
        let text: String = (0..len).map(|_| pool[next(pool.len())]).collect();
        let serialized = rfc9651::serialize_display_string(&text).to_string();
        assert_eq!(serialized, ItemSerializer::new(RefBareItem::DisplayString(&text)).finish(), "{text:?}");
        let ours = rfc9651::parse_display_string(&serialized).ok().map(|(text, _)| text.into_owned());
        assert_eq!(ours.as_deref(), Some(text.as_str()));
        for candidate in [text.clone(), format!("%\"{text}\""), format!("%\"{}\"", text.replace('%', "%2"))] {
            let ours = rfc9651::parse_display_string(&candidate)
                .ok()
                .filter(|(_, rest)| rest.is_empty())
                .map(|(text, _)| text.into_owned());
            assert_eq!(ours, sfv_parse(&candidate), "{candidate:?}");
        }
    }
}
