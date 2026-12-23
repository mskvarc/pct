//! The equivalences of `Pct`: normalization, custom normalizers, decoded octets, and hashing that agrees with each.

use super::chunked_hasher::CHUNK;
use crate::{AsciiCase, DecodedKey, NormalizedKey, Normalizer, Pct, PctBuf, rfc3986, rfc3987};
use core::cmp::Ordering;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    format,
    hash::{Hash, Hasher},
    vec::Vec,
};

/// `text` as a `Pct`.
fn pct(text: &str) -> &Pct {
    Pct::new(text).unwrap()
}

#[test]
fn a_decoded_tilde_and_upper_case_hex_normalize_to_the_same_path() {
    let (a, b) = (pct("%7euser/%2fa%2F"), pct("~user/%2Fa%2F"));
    assert!(a != b && a.eq_normalized(b));
    assert_eq!(a.normalize().as_str(), "~user/%2Fa%2F");
    assert!(matches!(b.normalize(), Cow::Borrowed(_)));
    assert!(b.is_normalized() && !a.is_normalized());
    assert_eq!(a.cmp_normalized(b), Ordering::Equal);
}

#[test]
fn normalizers_decode_their_set_and_lower_their_case() {
    let host = Normalizer::RFC3986.with_ascii_case(AsciiCase::Lower);
    assert_eq!(pct("ExAmPle%2Ecom%2f").normalize_with(&host).as_str(), "example.com%2F");
    let iri = Normalizer::RFC3986.with_decode_set(rfc3987::IUNRESERVED);
    assert_eq!(pct("caf%C3%A9%E2%80%8E%ff").normalize_with(&iri).as_str(), "café%E2%80%8E%FF");
    assert!(pct("CAF%c3%a9").eq_normalized_with(
        pct("caf%C3%A9"),
        &Normalizer::RFC3986.with_decode_set(rfc3986::UNRESERVED).with_ascii_case(AsciiCase::Lower)
    ));
    assert!(!pct("CAF").eq_normalized(pct("caf")));
}

/// A hasher that records every call with its bytes, so that a stream cut in different places makes different calls.
#[derive(Default)]
struct Calls(Vec<Vec<u8>>);

impl Hasher for Calls {
    fn finish(&self) -> u64 {
        0
    }

    fn write(&mut self, bytes: &[u8]) {
        self.0.push(bytes.to_vec());
    }
}

/// The calls that `hash` makes on a [`Calls`] hasher.
fn calls(hash: impl FnOnce(&mut Calls)) -> Vec<Vec<u8>> {
    let mut hasher = Calls::default();
    hash(&mut hasher);
    hasher.0
}

/// Asserts that `a` and `b` make the same calls through `hash`, among them a whole chunk, so that their streams cross a
/// chunk boundary.
fn assert_same_calls(a: &str, b: &str, hash: impl Fn(&Pct, &mut Calls)) {
    let made = calls(|state| hash(pct(a), state));
    assert_eq!(made, calls(|state| hash(pct(b), state)), "{a} {b}");
    assert!(made.iter().any(|call| call.len() == CHUNK), "{a} {made:?}");
}

#[test]
fn hashes_agree_with_each_equivalence_across_chunks() {
    let lower = Normalizer::RFC3986.with_ascii_case(AsciiCase::Lower);
    // Pairs with equal normal forms, one of them escaped so that its chunks end at other places in its text. The normal
    // form of the third pair has a chunk boundary inside an escape.
    for (a, b) in [
        ("%7e".repeat(200), "~".repeat(200)),
        ("%41%7E".repeat(100), "A~".repeat(100)),
        (format!("x{}", "%2f".repeat(100)), format!("x{}", "%2F".repeat(100))),
    ] {
        assert_same_calls(&a, &b, Pct::hash_normalized);
        assert_same_calls(&a, &b, |pct, state| NormalizedKey::new(pct).hash(state));
    }
    assert_same_calls(&"A%42".repeat(100), &"ab".repeat(100), |pct, state| pct.hash_normalized_with(&lower, state));
    // Pairs with equal octets: an escaped text against one without escapes, which reaches the hasher another way, and
    // two escaped texts.
    for (a, b) in [
        ("%7e".repeat(200), "~".repeat(200)),
        ("%2F".repeat(300), "/".repeat(300)),
        ("a%2Fb".repeat(60), "a/b".repeat(60)),
        ("%2f".repeat(300), "%2F".repeat(300)),
    ] {
        assert_same_calls(&a, &b, Pct::hash_decoded);
        assert_same_calls(&a, &b, |pct, state| DecodedKey::new(pct).hash(state));
    }
    assert_ne!(calls(|state| pct("ab").hash_normalized(state)), calls(|state| pct("a").hash_normalized(state)));
    assert_ne!(
        calls(|state| pct(&"~".repeat(CHUNK)).hash_decoded(state)),
        calls(|state| pct(&"~".repeat(CHUNK + 1)).hash_decoded(state))
    );
}

#[test]
fn decoded_equality_compares_octets() {
    assert!(pct("a%2Fb").eq_decoded(pct("a/b")) && pct("%FF").eq_decoded(pct("%ff")));
    assert!(!pct("%2F").eq_decoded(pct("%2f%2f")));
    assert_eq!(pct("%41").cmp_decoded(pct("B")), Ordering::Less);
}

#[test]
fn keys_put_equivalent_strings_in_one_entry() {
    let mut normal: HashMap<NormalizedKey<PctBuf>, u32> = HashMap::new();
    *normal.entry(NormalizedKey::new("%7Ea".parse().unwrap())).or_default() += 1;
    *normal.entry(NormalizedKey::new("~a".parse().unwrap())).or_default() += 1;
    *normal.entry(NormalizedKey::new("~A".parse().unwrap())).or_default() += 1;
    assert_eq!(normal.len(), 2);
    let decoded: HashSet<DecodedKey<&Pct>> = [pct("a/b"), pct("a%2Fb"), pct("a%2fb"), pct("a%2F%62")]
        .into_iter()
        .map(DecodedKey::new)
        .collect();
    assert_eq!(decoded.len(), 1);
    let sorted: Vec<&str> = {
        let mut keys: Vec<NormalizedKey<&Pct>> = [pct("b"), pct("%61"), pct("a%2F")].into_iter().map(NormalizedKey::new).collect();
        keys.sort();
        keys.into_iter().map(|key| key.into_inner().as_str()).collect()
    };
    assert_eq!(sorted, ["%61", "a%2F", "b"]);
}
