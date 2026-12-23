//! Construction, access, splitting and decoding of `Pct`, and building, converting and looking up `PctBuf`.

use crate::{ErrorKind, Pct, PctBuf, Percent, pct, rfc3986, whatwg};
use core::ops::Range;
use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap, HashSet},
    format,
    string::{String, ToString},
    vec::Vec,
};

#[test]
fn construction_checks_escapes_and_characters() {
    assert!(Pct::new("").is_ok() && Pct::new("%00%ff%Ff").is_ok() && Pct::new("a b\u{0}é").is_ok());
    for (text, at) in [("%", 0), ("a%", 1), ("a%4", 1), ("%4g", 0), ("%%41", 0), ("%41%", 3)] {
        let error = Pct::new(text).unwrap_err();
        assert_eq!((error.kind(), error.index()), (ErrorKind::InvalidEscape, at), "{text}");
    }
    let error = Pct::new_in("a%2Fb/c", &rfc3986::SEGMENT).unwrap_err();
    assert_eq!((error.kind(), error.index()), (ErrorKind::Disallowed, 5));
    let error = Pct::new_in("a/%2", &rfc3986::PATH).unwrap_err();
    assert_eq!((error.kind(), error.index()), (ErrorKind::InvalidEscape, 2));
    let error = Pct::from_bytes(b"%41\xFF").unwrap_err();
    assert_eq!((error.kind(), error.index()), (ErrorKind::InvalidUtf8, 3));
    assert_eq!(Pct::new_const("a%41").map(Pct::as_str), Some("a%41"));
    assert_eq!(Pct::new_const("a%4"), None);
    assert_eq!(pct!("x%20y").as_str(), "x%20y");
}

#[test]
fn accessors_count_bytes_and_escapes() {
    let pct = Pct::new("a%20b%2F").unwrap();
    assert_eq!((pct.len(), pct.escape_count(), pct.decoded_len(), pct.has_escapes()), (8, 2, 4, true));
    assert!(Pct::new("").unwrap().is_empty());
    assert!(!Pct::new("abc").unwrap().has_escapes());
    assert_eq!(<Pct as AsRef<[u8]>>::as_ref(pct), b"a%20b%2F");
    assert_eq!(format!("{pct} {pct:?}"), "a%20b%2F \"a%20b%2F\"");
}

#[test]
fn slices_end_on_escape_boundaries() {
    let pct = Pct::new("a%20b").unwrap();
    assert_eq!(pct.get(1..4).map(Pct::as_str), Some("%20"));
    assert_eq!(pct.get(..=0).map(Pct::as_str), Some("a"));
    assert_eq!(pct.get(4..).map(Pct::as_str), Some("b"));
    assert_eq!(pct.get(2..), None);
    assert_eq!(pct.get(..3), None);
    assert_eq!(pct.get(0..9), None);
    assert_eq!(pct.get(Range { start: 3, end: 1 }), None);
    assert!(pct.is_boundary(0) && pct.is_boundary(4) && pct.is_boundary(5) && !pct.is_boundary(2) && !pct.is_boundary(3));
    let multibyte = Pct::new("é").unwrap();
    assert_eq!(multibyte.get(1..), None);
}

#[test]
fn splitting_skips_escapes_and_refuses_percent() {
    let pct = Pct::new("a=1&b=%26&&c").unwrap();
    let pairs: Vec<&str> = pct.split(b'&').map(Pct::as_str).collect();
    assert_eq!(pairs, ["a=1", "b=%26", "", "c"]);
    assert_eq!(pct.split_once(b'=').map(|(a, b)| (a.as_str(), b.as_str())), Some(("a", "1&b=%26&&c")));
    assert_eq!(pct.split_once(b'%'), None);
    assert_eq!(pct.split_once(0xC3), None);
}

#[test]
fn decoding_gives_octets_and_checked_text() {
    let pct = Pct::new("%E2%82%AC%FF").unwrap();
    assert_eq!(&*pct.decode(), b"\xE2\x82\xAC\xFF");
    assert_eq!(pct.decode_utf8().unwrap_err().valid_up_to(), 3);
    assert_eq!(pct.decode_utf8_lossy(), "€\u{FFFD}");
    assert!(matches!(Pct::new("plain").unwrap().decode(), Cow::Borrowed(b"plain")));
    assert!(matches!(Pct::new("plain").unwrap().decode_utf8(), Ok(Cow::Borrowed("plain"))));
    let mut out = [0u8; 4];
    assert_eq!(pct.decode_to_slice(&mut out), Ok(4));
    assert_eq!(pct.decode_to_slice(&mut out[..3]).unwrap_err().required(), 4);
    assert_eq!(Pct::new("%C0%AF").unwrap().decode_utf8().ok(), None);
}

#[test]
fn equality_ordering_and_hashing_are_those_of_the_text() {
    let (a, b) = (Pct::new("%41").unwrap(), Pct::new("A").unwrap());
    assert_ne!(a, b);
    assert!(a < b);
    let set: HashSet<&Pct> = [a, b, Pct::new("%41").unwrap()].into_iter().collect();
    assert_eq!(set.len(), 2);
    assert_eq!(a.to_string(), "%41");
}

#[test]
fn pushed_text_is_encoded_or_checked_and_a_refused_push_changes_nothing() {
    let mut buf = PctBuf::with_capacity(16);
    assert!(buf.capacity() >= 16 && buf.is_empty());
    buf.push_encoded("a b%", &rfc3986::SEGMENT.encoder());
    buf.push_pct(pct!("%2F"));
    buf.push_literal("c=d", &rfc3986::QUERY).unwrap();
    assert_eq!(buf.as_str(), "a%20b%25%2Fc=d");
    let error = buf.push_literal("e%41", &rfc3986::QUERY).unwrap_err();
    assert_eq!((error.kind(), error.index()), (ErrorKind::Disallowed, 1));
    assert_eq!(buf.as_str(), "a%20b%25%2Fc=d");
    buf.push_encoded("%41%", &rfc3986::SEGMENT.encoder().with_percent(Percent::Keep));
    assert_eq!(buf.as_str(), "a%20b%25%2Fc=d%41%25");
    buf.clear();
    assert!(buf.is_empty());
}

#[test]
fn owned_strings_are_checked_and_given_back() {
    assert_eq!(PctBuf::from_string(String::from("a%20")).unwrap().into_string(), "a%20");
    let refused = PctBuf::from_string(String::from("a%2")).unwrap_err();
    assert_eq!((refused.error().index(), refused.input().as_str()), (1, "a%2"));
    assert_eq!(refused.into_input(), "a%2");
    assert!(PctBuf::from_string_in(String::from("a/b"), &rfc3986::SEGMENT).is_err());
    assert_eq!("x%41".parse::<PctBuf>().unwrap(), *Pct::new("x%41").unwrap());
    assert!(PctBuf::try_from(String::from("%")).is_err());
}

#[test]
fn decoding_in_place_reuses_the_buffer() {
    assert_eq!(PctBuf::from(Pct::new("a%20b%E2%82%AC").unwrap()).into_decoded(), "a b€".as_bytes());
    assert_eq!(PctBuf::encode("q=1 & 2", &whatwg::COMPONENT).into_decoded(), b"q=1 & 2");
    assert_eq!(PctBuf::new().into_decoded(), b"");
}

#[test]
fn maps_find_entries_by_pct_and_by_str() {
    let mut map = HashMap::new();
    map.insert(PctBuf::encode("a b", &whatwg::COMPONENT), 1);
    assert_eq!(map.get(Pct::new("a%20b").unwrap()), Some(&1));
    assert_eq!(map.get("a%20b"), Some(&1));
    assert_eq!(map.get("a b"), None);
    let ordered: BTreeSet<PctBuf> = ["b", "%41", "a"].into_iter().map(|text| text.parse().unwrap()).collect();
    assert_eq!(ordered.iter().map(|buf| buf.as_str()).collect::<String>(), "%41ab");
}
