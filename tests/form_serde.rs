//! Typed reading of forms against `serde_urlencoded` 0.7.1 on generated forms and on integers of every length, which
//! must read to the same values and fail with the same messages, lists against the pairs of `form::parse`, and
//! `serde_path_to_error` naming the member that does not read.

use pct::form::{self, Deserializer};
use serde::{Deserialize, de::DeserializeOwned};
use std::{collections::BTreeMap, fmt::Debug};

/// The names the generated forms draw from: the members of the types below, plain and with an escape, names that no
/// type has, and the empty name.
const NAMES: [&str; 14] = ["exact", "n", "x", "size", "q", "id", "limit", "offset", "bogus", "%6E", "%71", "a+b", "é", ""];

/// The values the generated forms draw from: what each member reads and what it refuses, with the `+`, the escapes
/// and the bytes that a decoder can get wrong.
const VALUES: [&str; 28] = [
    "true",
    "false",
    "yes",
    "3",
    "+3",
    "%2B3",
    "-1",
    "127",
    "128",
    "99999999999",
    "1e3",
    "inf",
    "small",
    "large",
    "extra+large",
    "extra%20large",
    "huge",
    "a+b%2Bc",
    "%zz%",
    "%FF",
    "%C3%A9",
    "a=b",
    "é",
    "%",
    "%4",
    "\0",
    "urn:example:a:1",
    "",
];

/// A choice of three, one of them under a name that a form writes with `+` or an escape.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Size {
    /// Read from `small`.
    Small,
    /// Read from `large`.
    Large,
    /// Read from `extra large`.
    #[serde(rename = "extra large")]
    ExtraLarge,
}

/// Text behind a newtype struct.
#[derive(Debug, PartialEq, Deserialize)]
struct Name(String);

/// A query that refuses the names it does not know, with a member of each kind that a value reads as.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Strict {
    /// A flag.
    exact: Option<bool>,
    /// An unsigned number.
    n: Option<u32>,
    /// A floating-point number.
    x: Option<f64>,
    /// A unit variant.
    size: Option<Size>,
    /// Text behind a newtype struct.
    q: Option<Name>,
    /// Text.
    id: Option<String>,
}

/// A query that skips the names it does not know.
#[derive(Debug, PartialEq, Deserialize)]
struct Loose {
    /// A signed number.
    n: Option<i8>,
    /// Text that must be there.
    q: String,
}

/// A query with a flattened group, which serde buffers before it reads.
#[derive(Debug, PartialEq, Deserialize)]
struct Grouped {
    /// A member of the query itself.
    q: Option<String>,
    /// Another member of the query itself.
    exact: Option<bool>,
    /// The members of the group.
    #[serde(flatten)]
    page: Page,
}

/// The group of `Grouped`.
#[derive(Debug, PartialEq, Deserialize)]
struct Page {
    /// The first member of the group.
    limit: Option<String>,
    /// The second member of the group.
    offset: Option<String>,
}

/// A query whose members are lists, which skips the names it does not know.
#[derive(Debug, PartialEq, Deserialize)]
struct Listed {
    /// A list of text.
    #[serde(default)]
    n: Vec<String>,
    /// Another list of text.
    #[serde(default)]
    q: Vec<String>,
}

/// Generated forms: `count` strings of up to five sequences. A sequence is a name and a value joined by `=`, or now
/// and then a name alone, and the sequences are joined by `&`, now and then by two.
fn forms(count: usize) -> impl Iterator<Item = String> {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut below = move |bound: usize| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(state >> 33).unwrap() % bound
    };
    (0..count).map(move |_| {
        let mut form = String::new();
        for _ in 0..below(6) {
            if !form.is_empty() || below(8) == 0 {
                form.push_str(if below(8) == 0 { "&&" } else { "&" });
            }
            form.push_str(NAMES[below(NAMES.len())]);
            if below(8) != 0 {
                form.push('=');
                form.push_str(VALUES[below(VALUES.len())]);
            }
        }
        form
    })
}

/// Whether `input` reads into a `T`, after the check that it reads as `serde_urlencoded` reads it: to the same value
/// or with the same message.
fn reads_the_same<T: DeserializeOwned + PartialEq + Debug>(input: &[u8]) -> bool {
    let expected = serde_urlencoded::from_bytes::<T>(input).map_err(|error| error.to_string());
    let read = form::from_bytes::<T>(input).map_err(|error| error.to_string());
    assert_eq!(read, expected, "{}", input.escape_ascii());
    read.is_ok()
}

#[test]
fn typed_reading_agrees_with_serde_urlencoded() {
    const FORMS: usize = 20_000;
    let mut read = [0_usize; 6];
    for form in forms(FORMS) {
        // Without the second byte of each `é`, the form is not UTF-8.
        let broken: Vec<u8> = form.bytes().filter(|&byte| byte != 0xA9).collect();
        for input in [form.as_bytes(), &broken] {
            let results = [
                reads_the_same::<Strict>(input),
                reads_the_same::<Loose>(input),
                reads_the_same::<Grouped>(input),
                reads_the_same::<BTreeMap<String, String>>(input),
                reads_the_same::<Vec<(String, String)>>(input),
                reads_the_same::<()>(input),
            ];
            for (count, read) in read.iter_mut().zip(results) {
                *count += usize::from(read);
            }
        }
        assert_eq!(
            form::from_str::<Vec<(String, String)>>(&form).map_err(|error| error.to_string()),
            serde_urlencoded::from_str(&form).map_err(|error| error.to_string()),
            "{form}"
        );
    }
    // A map and a list of pairs read every form, and each other type reads some forms and refuses others.
    let [strict, loose, grouped, map, pairs, unit] = read;
    assert_eq!((map, pairs), (2 * FORMS, 2 * FORMS));
    for some in [strict, loose, grouped, unit] {
        assert!(some > FORMS / 20 && some < 2 * FORMS - FORMS / 20, "{read:?}");
    }
}

#[test]
fn integers_agree_with_serde_urlencoded() {
    // Numbers of every length on both sides of what each type holds, with zeros in front, a sign as written and as an
    // escape, and a byte that is no digit at either end: each reads to the same number or fails with the same message.
    // The types of 128 bits are not among them, which `serde_urlencoded` does not read.
    let mut read = 0;
    for len in 0..=21 {
        let largest: String = "184467440737095516159".chars().take(len).collect();
        for number in [largest, "9".repeat(len), format!("{:0>len$}", "1")] {
            for (before, after) in [
                ("", ""),
                ("-", ""),
                ("%2D", ""),
                ("+", ""),
                ("%2B", ""),
                ("", "a"),
                ("", "+"),
                ("0", ""),
                ("-0", ""),
            ] {
                let form = format!("n={before}{number}{after}");
                let results = [
                    reads_the_same::<Vec<(String, u8)>>(form.as_bytes()),
                    reads_the_same::<Vec<(String, u16)>>(form.as_bytes()),
                    reads_the_same::<Vec<(String, u32)>>(form.as_bytes()),
                    reads_the_same::<Vec<(String, u64)>>(form.as_bytes()),
                    reads_the_same::<Vec<(String, i8)>>(form.as_bytes()),
                    reads_the_same::<Vec<(String, i16)>>(form.as_bytes()),
                    reads_the_same::<Vec<(String, i32)>>(form.as_bytes()),
                    reads_the_same::<Vec<(String, i64)>>(form.as_bytes()),
                    reads_the_same::<Vec<(String, bool)>>(form.as_bytes()),
                ];
                read += results.into_iter().filter(|&read| read).count();
            }
        }
    }
    for flag in ["true", "false", "True", "1", "", "tru%65", "false+"] {
        assert_eq!(
            reads_the_same::<Vec<(String, bool)>>(format!("b={flag}").as_bytes()),
            matches!(flag, "true" | "false" | "tru%65")
        );
    }
    // Some numbers fit some types and no number fits a flag.
    assert!(read > 1_000 && read < 5_000, "{read}");
}

#[test]
fn lists_hold_the_values_of_each_name_in_order() {
    const FORMS: usize = 20_000;
    let mut longest = 0;
    for form in forms(FORMS) {
        // Without the second byte of each `é`, the form is not UTF-8.
        let broken: Vec<u8> = form.bytes().filter(|&byte| byte != 0xA9).collect();
        for input in [form.as_bytes(), &broken] {
            let mut lists = BTreeMap::<String, Vec<String>>::new();
            for (name, value) in form::parse(input) {
                lists
                    .entry(name.decode_utf8_lossy().into_owned())
                    .or_default()
                    .push(value.decode_utf8_lossy().into_owned());
            }
            assert_eq!(form::from_bytes(input).as_ref(), Ok(&lists), "{}", input.escape_ascii());
            let listed = Listed {
                n: lists.get("n").cloned().unwrap_or_default(),
                q: lists.get("q").cloned().unwrap_or_default(),
            };
            assert_eq!(form::from_bytes(input), Ok(listed), "{}", input.escape_ascii());
            longest = longest.max(lists.values().map(Vec::len).max().unwrap_or(0));
        }
    }
    // Some name comes three times or more in some form.
    assert!(longest >= 3, "{longest}");
}

#[test]
fn a_path_tracker_names_the_member_that_does_not_read() {
    let pairs = form::parse("q=a&n=abc&exact=true");
    let error = serde_path_to_error::deserialize::<_, Strict>(Deserializer::new(pairs)).unwrap_err();
    assert_eq!(error.path().to_string(), "n");
    assert_eq!(error.inner().name(), Some("n"));
    assert_eq!(error.inner().to_string(), "invalid digit found in string");
    let pairs = form::parse("limit=3&exact=maybe");
    let error = serde_path_to_error::deserialize::<_, Grouped>(Deserializer::new(pairs)).unwrap_err();
    assert_eq!(error.path().to_string(), "exact");
    assert_eq!(error.inner().to_string(), "provided string was not `true` or `false`");
    let pairs = form::parse("x=1&q=a&x=1e3&x=one");
    let error = serde_path_to_error::deserialize::<_, BTreeMap<String, Vec<f64>>>(Deserializer::new(pairs)).unwrap_err();
    assert_eq!(error.path().to_string(), "x[2]");
    assert_eq!(error.inner().to_string(), "invalid float literal");
}
