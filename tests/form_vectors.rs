//! The `application/x-www-form-urlencoded` cases with expected results from the test suites of Node.js, WPT, Go,
//! `CPython` and Ruby, as `tests/corpus/form/vectors.json` holds them, read by the parser, by serde and by the serializer.

use pct::form::{self, Field, Serializer};
use serde::Deserialize;
use std::{collections::BTreeMap, fs};

/// One case. Each suite states its result in the form that its own parser gives, so a case has one of them.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    /// The file under `tests/corpus` that the case is from.
    source: String,
    /// The form.
    #[serde(default)]
    input: String,
    /// The form as octets, one to a character, where it is not text.
    input_octets: Option<String>,
    /// The pairs in order.
    pairs: Option<Vec<(String, String)>>,
    /// The pairs in order as octets, one to a character.
    octets: Option<Vec<(String, String)>>,
    /// The values of each name in order.
    lists: Option<BTreeMap<String, Vec<String>>>,
    /// The decoded text of an input that is one field.
    text: Option<String>,
    /// The pairs serialized again.
    serialized: Option<String>,
}

/// The octets that the characters of `text` stand for.
fn octets(text: &str) -> Vec<u8> {
    text.chars().map(|c| u8::try_from(c).unwrap()).collect()
}

#[test]
fn every_suite_reads_as_it_expects() {
    let path = format!("{}/tests/corpus/form/vectors.json", env!("CARGO_MANIFEST_DIR"));
    let cases: Vec<Case> = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let mut sources = BTreeMap::<&str, usize>::new();
    for case in &cases {
        *sources.entry(&case.source).or_default() += 1;
        let input = case.input_octets.as_deref().map_or_else(|| case.input.clone().into_bytes(), octets);
        let shown = format!("{}: \"{}\"", case.source, input.escape_ascii());
        let parsed: Vec<(String, String)> = form::parse(&input)
            .map(|(name, value)| (name.decode_utf8_lossy().into_owned(), value.decode_utf8_lossy().into_owned()))
            .collect();
        let mut expected = 0;
        if let Some(pairs) = &case.pairs {
            assert_eq!(&parsed, pairs, "{shown}");
            assert_eq!(form::from_bytes::<Vec<(String, String)>>(&input).as_ref(), Ok(pairs), "{shown}");
            expected += 1;
        }
        if let Some(pairs) = &case.octets {
            let parsed: Vec<(Vec<u8>, Vec<u8>)> = form::parse(&input)
                .map(|(name, value)| (name.decode().into_owned(), value.decode().into_owned()))
                .collect();
            let pairs: Vec<(Vec<u8>, Vec<u8>)> = pairs.iter().map(|(name, value)| (octets(name), octets(value))).collect();
            assert_eq!(parsed, pairs, "{shown}");
            expected += 1;
        }
        if let Some(lists) = &case.lists {
            assert_eq!(form::from_bytes::<BTreeMap<String, Vec<String>>>(&input).as_ref(), Ok(lists), "{shown}");
            expected += 1;
        }
        if let Some(text) = &case.text {
            assert_eq!(Field::new(&input).decode_utf8_lossy(), *text, "{shown}");
            expected += 1;
        }
        assert_eq!(expected, 1, "{shown}");
        if let Some(serialized) = &case.serialized {
            let mut out = String::new();
            Serializer::new(&mut out).extend_pairs(parsed.iter().map(|(name, value)| (name, value)));
            assert_eq!(out, *serialized, "{shown}");
        }
    }
    assert_eq!(sources.len(), 6, "{sources:?}");
    assert!(cases.len() > 200, "{sources:?}");
}
