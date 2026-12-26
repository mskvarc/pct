//! About 420 000 real-world URLs, from the 100 most visited websites, Wikipedia, the files of a Linux system and a URL
//! shortener's tests, through validation, decoding in one pass and after validation, normalization, the IRI mappings and
//! encoders, against `percent-encoding` where they overlap.
//!
//! The queries of those URLs, and about 250 000 forms from recorded browsing, attacks, links and URLs of Common Crawl and
//! the fuzz corpora of other parsers, through form parsing, typed reading and serializing, against a parser that reads a
//! byte at a time, `form_urlencoded`, `serde_urlencoded` and `serde_html_form`.

#[path = "support/escapes.rs"]
mod escapes;
#[path = "support/sets.rs"]
mod sets;

use escapes::first_bad_escape;
use pct::{
    Pct,
    form::{self, Field, Serializer},
    rfc3986,
    rfc3987,
    whatwg,
};
use percent_encoding::{percent_decode, utf8_percent_encode};
use serde::{Deserialize, de::DeserializeOwned};
use sets::NOT_UNRESERVED;
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    fmt::{Debug, Display},
    fs,
    str::FromStr,
    thread,
};

/// The URLs of every list.
fn urls() -> Vec<String> {
    let dir = format!("{}/tests/corpus/urls", env!("CARGO_MANIFEST_DIR"));
    let mut urls = Vec::new();
    for name in ["top100.txt", "wikipedia_100k.txt", "linux_files.txt", "kasztp.txt"] {
        let text = fs::read_to_string(format!("{dir}/{name}")).unwrap_or_else(|error| panic!("{name}: {error}; run tests/corpus/fetch-urls.sh"));
        urls.extend(text.trim_start_matches('\u{FEFF}').lines().filter(|line| !line.is_empty()).map(str::to_owned));
    }
    urls
}

#[test]
#[ignore = "needs the URL lists of tests/corpus/fetch-urls.sh"]
fn real_urls_survive_every_operation() {
    let urls = urls();
    assert!(urls.len() > 400_000, "{}", urls.len());
    let mut valid = 0;
    for url in &urls {
        let lenient = percent_decode(url.as_bytes()).collect::<Vec<u8>>();
        assert_eq!(pct::decode_lenient(url.as_bytes()).into_bytes(), lenient, "{url}");
        assert_eq!(Pct::new(url).is_ok(), first_bad_escape(url.as_bytes()).is_none(), "{url}");
        let uri = rfc3987::to_uri(url);
        assert_eq!(percent_decode(uri.as_bytes()).collect::<Vec<u8>>(), lenient, "{url}");
        for encoder in [whatwg::COMPONENT, rfc3986::UNRESERVED.encoder(), rfc3986::PATH.encoder()] {
            let encoded = encoder.encode(url).to_string();
            assert_eq!(&*Pct::new(&encoded).unwrap().decode(), url.as_bytes(), "{url}");
        }
        assert_eq!(
            rfc3986::UNRESERVED.encoder().encode(url).to_string(),
            utf8_percent_encode(url, NOT_UNRESERVED).to_string()
        );
        assert_eq!(
            pct::decode(url).map(|decoded| decoded.to_vec()).map_err(|error| (error.kind(), error.index())),
            Pct::new(url).map(|pct| pct.decode().to_vec()).map_err(|error| (error.kind(), error.index())),
            "{url}"
        );
        let Ok(pct) = Pct::new(url) else { continue };
        valid += 1;
        assert_eq!(&*pct.decode(), &lenient[..], "{url}");
        assert_eq!(pct.decoded_len(), lenient.len(), "{url}");
        let normal = pct.normalize();
        assert!(normal.is_normalized() && pct.eq_normalized(&normal), "{url}");
        assert_eq!(normal.normalize().as_str(), normal.as_str(), "{url}");
        assert_eq!(pct.normalized_bytes().collect::<Vec<u8>>(), normal.as_bytes(), "{url}");
        let iri = rfc3987::to_iri(pct);
        assert_eq!(&*iri.decode(), &lenient[..], "{url}");
        assert_eq!(percent_decode(rfc3987::to_uri(iri.as_str()).as_bytes()).collect::<Vec<u8>>(), lenient, "{url}");
        let segments: Vec<&str> = pct.split(b'/').map(Pct::as_str).collect();
        assert_eq!(segments.join("/"), *url);
    }
    assert!(valid > 400_000, "{valid}");
}

/// The distinct queries of the URLs and every form of `tests/corpus/forms`.
fn forms() -> BTreeSet<Vec<u8>> {
    let mut forms: BTreeSet<Vec<u8>> = urls()
        .iter()
        .filter_map(|url| url.split('#').next()?.split_once('?'))
        .map(|(_, query)| query.as_bytes().to_vec())
        .collect();
    let dir = format!("{}/tests/corpus/forms", env!("CARGO_MANIFEST_DIR"));
    for name in ["waf.bin", "attacks.bin", "wat.bin", "index.bin"] {
        let data = fs::read(format!("{dir}/{name}")).unwrap_or_else(|error| panic!("{name}: {error}; run tests/corpus/fetch-forms.py"));
        let mut rest = &data[..];
        while let Some((len, after)) = rest.split_first_chunk() {
            let (form, after) = after.split_at(usize::try_from(u32::from_le_bytes(*len)).unwrap());
            forms.insert(form.to_vec());
            rest = after;
        }
    }
    let files = fs::read_dir(format!("{dir}/fuzz")).unwrap_or_else(|error| panic!("fuzz: {error}; run tests/corpus/fetch-forms.py"));
    forms.extend(files.map(|file| fs::read(file.unwrap().path()).unwrap()));
    forms
}

/// The pairs of `form` as written, by the steps of the WHATWG parser (URL section 5.1).
fn split(form: &[u8]) -> Vec<(&[u8], &[u8])> {
    form.split(|&byte| byte == b'&')
        .filter(|sequence| !sequence.is_empty())
        .map(|sequence| {
            let mut parts = sequence.splitn(2, |&byte| byte == b'=');
            (parts.next().unwrap_or_default(), parts.next().unwrap_or_default())
        })
        .collect()
}

/// The octets of the name or value `field`, a byte at a time.
fn octets(field: &[u8]) -> Vec<u8> {
    let digit = |at: usize| field.get(at).and_then(|&byte| char::from(byte).to_digit(16));
    let (mut octets, mut at) = (Vec::new(), 0);
    while let Some(&byte) = field.get(at) {
        at += 1;
        octets.push(match (byte, digit(at), digit(at + 1)) {
            (b'%', Some(high), Some(low)) => {
                at += 2;
                u8::try_from(high * 16 + low).unwrap()
            }
            (b'+', ..) => b' ',
            _ => byte,
        });
    }
    octets
}

/// Reads `field` as a `T`, which must be what `FromStr` makes of its `text`, message included.
fn reads_as_from_str<T: DeserializeOwned + FromStr<Err: Display> + Debug>(field: Field<'_>, text: &str) {
    let ours = T::deserialize(field).map_err(|error| error.to_string());
    let theirs = text.parse::<T>().map_err(|error| error.to_string());
    // Compared as shown, since a NaN is not equal to itself.
    assert_eq!(format!("{ours:?}"), format!("{theirs:?}"), "{text:?}");
}

/// Members that are lists under common names, more of them than are searched for before the names are indexed.
#[derive(Deserialize)]
struct Lists {
    /// The values of `id`.
    #[serde(default)]
    id: Vec<String>,
    /// The values of `q`.
    #[serde(default)]
    q: Vec<String>,
    /// The values of `p`.
    #[serde(default)]
    p: Vec<String>,
    /// The values of `v`.
    #[serde(default)]
    v: Vec<String>,
    /// The values of `page`.
    #[serde(default)]
    page: Vec<String>,
    /// The values of `utm_source`.
    #[serde(default)]
    utm_source: Vec<String>,
    /// The values of `url`.
    #[serde(default)]
    url: Vec<String>,
    /// The values of `lang`.
    #[serde(default)]
    lang: Vec<String>,
    /// The values of the empty name.
    #[serde(default, rename = "")]
    empty: Vec<String>,
}

/// Holds every way to read `form` to the parser that reads a byte at a time and to the other crates.
fn check_form(form: &[u8]) {
    let shown = form.escape_ascii();
    let fields: Vec<(Field<'_>, Field<'_>)> = form::parse(form).collect();
    let raw: Vec<(&[u8], &[u8])> = fields.iter().map(|(name, value)| (name.raw(), value.raw())).collect();
    assert_eq!(raw, split(form), "{shown}");
    let mut pairs = Vec::new();
    for (name, value) in &fields {
        for field in [name, value] {
            let octets = octets(field.raw());
            assert_eq!(*field.decode(), octets, "{shown}");
            assert_eq!(*Field::new(field.raw()).decode(), octets, "{shown}");
            assert_eq!(field.decode_utf8_lossy(), String::from_utf8_lossy(&octets), "{shown}");
            assert_eq!(field.decode_utf8().map(Cow::into_owned).ok(), String::from_utf8(octets).ok(), "{shown}");
        }
        let text = value.decode_utf8_lossy();
        reads_as_from_str::<u8>(*value, &text);
        reads_as_from_str::<u64>(*value, &text);
        reads_as_from_str::<i64>(*value, &text);
        reads_as_from_str::<i128>(*value, &text);
        reads_as_from_str::<f64>(*value, &text);
        reads_as_from_str::<bool>(*value, &text);
        pairs.push((name.decode_utf8_lossy().into_owned(), text.into_owned()));
    }
    assert_eq!(form_urlencoded::parse(form).into_owned().collect::<Vec<_>>(), pairs, "{shown}");
    assert_eq!(serde_urlencoded::from_bytes::<Vec<(String, String)>>(form).as_ref(), Ok(&pairs), "{shown}");
    assert_eq!(form::from_bytes::<Vec<(String, String)>>(form).as_ref(), Ok(&pairs), "{shown}");

    let mut lists = BTreeMap::<String, Vec<String>>::new();
    for (name, value) in &pairs {
        lists.entry(name.clone()).or_default().push(value.clone());
    }
    assert_eq!(form::from_bytes::<BTreeMap<String, Vec<String>>>(form).as_ref(), Ok(&lists), "{shown}");
    assert_eq!(
        serde_html_form::from_bytes::<BTreeMap<String, Vec<String>>>(form).as_ref(),
        Ok(&lists),
        "{shown}"
    );
    assert_eq!(
        form::from_bytes::<BTreeMap<String, String>>(form),
        Ok(pairs.iter().cloned().collect()),
        "{shown}"
    );
    let read = form::from_bytes::<Lists>(form).unwrap();
    for (name, values) in [
        ("id", read.id),
        ("q", read.q),
        ("p", read.p),
        ("v", read.v),
        ("page", read.page),
        ("utm_source", read.utm_source),
        ("url", read.url),
        ("lang", read.lang),
        ("", read.empty),
    ] {
        assert_eq!(values, lists.remove(name).unwrap_or_default(), "{name:?} of {shown}");
    }

    let mut body = String::new();
    Serializer::new(&mut body).extend_pairs(pairs.iter().map(|(name, value)| (name, value)));
    assert_eq!(body, form_urlencoded::Serializer::new(String::new()).extend_pairs(&pairs).finish(), "{shown}");
    assert_eq!(form::from_str::<Vec<(String, String)>>(&body), Ok(pairs), "{shown}");
}

#[test]
#[ignore = "needs the URL lists of tests/corpus/fetch-urls.sh and the forms of tests/corpus/fetch-forms.py"]
fn real_forms_read_alike_everywhere() {
    let forms: Vec<Vec<u8>> = forms().into_iter().collect();
    assert!(forms.len() > 200_000, "{}", forms.len());
    let threads = thread::available_parallelism().map_or(1, usize::from).min(8);
    thread::scope(|scope| {
        for first in 0..threads {
            let forms = forms.iter().skip(first).step_by(threads);
            scope.spawn(move || forms.for_each(|form| check_form(form)));
        }
    });
}
