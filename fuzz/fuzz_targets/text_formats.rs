//! Form parsing and serializing against the WHATWG parser and serializer, RFC 9651 Display Strings against the RFC,
//! and typed reading of forms against the pairs of the parser.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pct::{form, fuzzing};
use serde::Deserialize;
use std::{borrow::Cow, collections::BTreeMap};

fuzz_target!(|data: &[u8]| {
    fuzzing::text_formats(data);
    typed(data);
});

/// A pair read as text and as octets, each lent when the form can lend it.
#[derive(Debug, PartialEq, Deserialize)]
struct Pair<'a>(#[serde(borrow)] Cow<'a, str>, #[serde(borrow)] Cow<'a, [u8]>);

/// A query with a member of each kind that a value is parsed as, and a group that serde buffers before it reads.
#[derive(Deserialize)]
struct Query {
    /// A signed number.
    n: Option<i64>,
    /// An unsigned number wider than a machine word.
    w: Option<u128>,
    /// A floating-point number.
    x: Option<f64>,
    /// A flag.
    b: Option<bool>,
    /// A character.
    c: Option<char>,
    /// A unit variant.
    k: Option<Kind>,
    /// A list.
    #[serde(default)]
    l: Vec<String>,
    /// Every pair under another name.
    #[serde(flatten)]
    rest: BTreeMap<String, String>,
}

/// The variants of `Query::k`.
#[derive(Deserialize)]
enum Kind {
    /// Read from `A`.
    A,
    /// Read from `B`.
    B,
}

/// Typed reading of the form `data`. A list of pairs is the pairs of `form::parse`, in order, each with the text and
/// the octets of its `Field`, lent exactly when the field lends them; a list of owned strings is the same text; a map
/// of lists has the values of each name in order; and a struct reads or is refused without a panic, with every pair
/// it does not name in its list or in its group.
fn typed(data: &[u8]) {
    let fields: Vec<(form::Field<'_>, form::Field<'_>)> = form::parse(data).collect();
    let pairs: Vec<Pair<'_>> = fields.iter().map(|(name, value)| Pair(name.decode_utf8_lossy(), value.decode())).collect();
    let read = form::from_bytes::<Vec<Pair<'_>>>(data);
    assert_eq!(read.as_ref(), Ok(&pairs));
    for (Pair(name, value), Pair(read_name, read_value)) in pairs.iter().zip(read.iter().flatten()) {
        assert_eq!(matches!(name, Cow::Borrowed(_)), matches!(read_name, Cow::Borrowed(_)));
        assert_eq!(matches!(value, Cow::Borrowed(_)), matches!(read_value, Cow::Borrowed(_)));
    }
    let text: Vec<(String, String)> = pairs
        .iter()
        .map(|Pair(name, value)| (name.to_string(), String::from_utf8_lossy(value).into_owned()))
        .collect();
    let mut lists = BTreeMap::<String, Vec<String>>::new();
    for (name, value) in &text {
        lists.entry(name.clone()).or_default().push(value.clone());
    }
    assert_eq!(form::from_bytes::<BTreeMap<String, Vec<String>>>(data), Ok(lists));
    assert_eq!(form::from_bytes::<Vec<(String, String)>>(data), Ok(text));
    assert_eq!(form::from_bytes::<()>(data).is_ok(), fields.is_empty());
    if let Ok(query) = form::from_bytes::<Query>(data) {
        let members = [
            query.n.is_some(),
            query.w.is_some(),
            query.x.is_some(),
            query.b.is_some(),
            query.c.is_some(),
            query.k.is_some(),
        ];
        let named = members.iter().filter(|&&member| member).count();
        // A name that comes twice is one entry of the group.
        assert!(named + query.l.len() + query.rest.len() <= fields.len());
    }
}
