//! The WHATWG sets, strict and lenient decoding and forms against `percent-encoding`, `form_urlencoded` and
//! `urlencoding`, and the URN encoders and normal form against `urn-rs` 1.0.0, on generated inputs that mix `%`, hex
//! digits, delimiters and non-ASCII.

#[path = "support/escapes.rs"]
mod escapes;

use escapes::first_bad_escape;
use form_urlencoded::Serializer as UrlencodedSerializer;
use pct::{
    Encoder,
    Pct,
    form::{self, Serializer},
    rfc3986,
    rfc8141,
    whatwg,
};
use percent_encoding::{AsciiSet, CONTROLS, percent_decode, utf8_percent_encode};
use std::borrow::Cow;
use urn_rs::{UrnBuilder, percent as urn_percent};

/// The WHATWG percent-encode sets as `percent-encoding` builds them, `%` included where the encoder escapes it.
const FRAGMENT: &AsciiSet = &CONTROLS.add(b' ').add(b'"').add(b'<').add(b'>').add(b'`');
/// The query percent-encode set.
const QUERY: &AsciiSet = &CONTROLS.add(b' ').add(b'"').add(b'#').add(b'<').add(b'>');
/// The special-query percent-encode set.
const SPECIAL_QUERY: &AsciiSet = &QUERY.add(b'\'');
/// The path percent-encode set.
const PATH: &AsciiSet = &QUERY.add(b'?').add(b'^').add(b'`').add(b'{').add(b'}');
/// The userinfo percent-encode set.
const USERINFO: &AsciiSet = &PATH.add(b'/').add(b':').add(b';').add(b'=').add(b'@').add(b'[').add(b'\\').add(b']').add(b'|');
/// The component percent-encode set, with `%`.
const COMPONENT: &AsciiSet = &USERINFO.add(b'$').add(b'&').add(b'+').add(b',').add(b'%');

/// Generated inputs: `count` strings of characters picked from a pool biased towards escapes.
fn inputs(count: usize) -> impl Iterator<Item = String> {
    let pool = [
        "%", "%41", "%e9", "%C3%A9", "%zz", "%4", "+", " ", "a", "Z", "0", "/", "?", "#", "&", "=", "'", "\"", "<", "\\", "^", "{", "|", "~", "\0", "\u{7F}",
        "é", "€", "😀",
    ];
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    (0..count).map(move |_| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        let len = usize::try_from(state >> 58).unwrap();
        (0..len)
            .map(|k| {
                state = state.rotate_left(7) ^ u64::try_from(k).unwrap();
                pool[usize::try_from(state >> 40).unwrap() % pool.len()]
            })
            .collect()
    })
}

#[test]
fn whatwg_sets_agree_with_percent_encoding() {
    let pairs: [(Encoder, &AsciiSet); 6] = [
        (whatwg::FRAGMENT, FRAGMENT),
        (whatwg::QUERY, QUERY),
        (whatwg::SPECIAL_QUERY, SPECIAL_QUERY),
        (whatwg::PATH, PATH),
        (whatwg::USERINFO, USERINFO),
        (whatwg::COMPONENT, COMPONENT),
    ];
    for input in inputs(20_000) {
        for (encoder, set) in pairs {
            assert_eq!(encoder.encode(&input).to_string(), utf8_percent_encode(&input, set).to_string(), "{input:?}");
        }
        assert_eq!(
            whatwg::C0_CONTROL.encode(&input).to_string(),
            utf8_percent_encode(&input, CONTROLS).to_string(),
            "{input:?}"
        );
    }
}

#[test]
fn strict_decoding_agrees_with_percent_encoding() {
    let mut faults = 0;
    for input in inputs(20_000) {
        match pct::decode(&input) {
            Ok(decoded) => {
                assert_eq!(first_bad_escape(input.as_bytes()), None, "{input:?}");
                assert_eq!(*decoded, percent_decode(input.as_bytes()).collect::<Vec<u8>>(), "{input:?}");
            }
            Err(error) => {
                assert_eq!(Some(error.index()), first_bad_escape(input.as_bytes()), "{input:?}");
                faults += 1;
            }
        }
    }
    assert!(faults > 1000, "only {faults} inputs with a bad escape");
}

#[test]
fn lenient_decoding_agrees_with_percent_encoding() {
    for input in inputs(20_000) {
        assert_eq!(
            pct::decode_lenient(input.as_bytes()).into_bytes(),
            percent_decode(input.as_bytes()).collect::<Vec<u8>>(),
            "{input:?}"
        );
    }
}

#[test]
fn forms_agree_with_form_urlencoded() {
    for input in inputs(20_000) {
        let ours: Vec<(String, String)> = form::parse(input.as_bytes())
            .map(|(name, value)| (name.decode_utf8_lossy().into_owned(), value.decode_utf8_lossy().into_owned()))
            .collect();
        let theirs: Vec<(String, String)> = form_urlencoded::parse(input.as_bytes())
            .map(|(name, value)| (name.into_owned(), value.into_owned()))
            .collect();
        assert_eq!(ours, theirs, "{input:?}");
        let mut body = String::new();
        Serializer::new(&mut body).extend_pairs(theirs.iter().map(|(name, value)| (name.as_str(), value.as_str())));
        assert_eq!(body, UrlencodedSerializer::new(String::new()).extend_pairs(&theirs).finish(), "{input:?}");
    }
}

#[test]
fn unreserved_encoding_agrees_with_urlencoding() {
    for input in inputs(20_000) {
        assert_eq!(
            rfc3986::UNRESERVED.encoder().encode(&input).to_string(),
            urlencoding::encode(&input),
            "{input:?}"
        );
        let ours = pct::decode_lenient(input.as_bytes()).into_utf8().ok().map(Cow::into_owned);
        assert_eq!(ours, urlencoding::decode(&input).ok().map(Cow::into_owned), "{input:?}");
    }
}

#[test]
fn urn_encoders_agree_with_urn_rs() {
    for input in inputs(20_000) {
        let nss = rfc8141::encode_nss(&input).to_string();
        let r = rfc8141::encode_r_component(&input).to_string();
        let q = rfc8141::encode_q_component(&input).to_string();
        let f = rfc8141::encode_f_component(&input).to_string();
        assert_eq!(rfc8141::encode_q_param(&input).to_string(), urn_percent::encode_q_param(&input), "{input:?}");
        assert_eq!(f, urn_percent::encode_f_component(&input).unwrap(), "{input:?}");
        for encoded in [&nss, &r, &q, &f] {
            assert_eq!(&*Pct::new(encoded).unwrap().decode(), input.as_bytes(), "{input:?}");
        }
        if input.is_empty() {
            continue;
        }
        assert_eq!(nss, urn_percent::encode_nss(&input).unwrap(), "{input:?}");
        assert_eq!(r, urn_percent::encode_r_component(&input).unwrap(), "{input:?}");
        assert_eq!(q, urn_percent::encode_q_component(&input).unwrap(), "{input:?}");
        let urn = UrnBuilder::new("example", &nss)
            .r_component(Some(&r))
            .q_component(Some(&q))
            .f_component(Some(&f))
            .build()
            .unwrap();
        assert_eq!(
            (urn.nss(), urn.r_component(), urn.q_component(), urn.f_component()),
            (&*nss, Some(&*r), Some(&*q), Some(&*f))
        );
    }
}

#[test]
fn the_urn_normal_form_agrees_with_urn_rs() {
    let mut compared = 0;
    for input in inputs(20_000) {
        let Ok(pct) = Pct::new_in(&input, &rfc8141::NSS) else {
            continue;
        };
        let Ok(urn) = UrnBuilder::new("example", &input).build() else {
            continue;
        };
        let normal = pct.normalize_with(&rfc8141::NORMALIZER);
        assert_eq!(normal.as_str(), urn.nss(), "{input:?}");
        let mut upper = input.clone();
        rfc8141::uppercase_escapes(&mut upper);
        assert_eq!(upper, normal.as_str(), "{input:?}");
        compared += 1;
    }
    assert!(compared > 100, "only {compared} components compared");
}
