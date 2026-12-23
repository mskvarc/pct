//! About 420 000 real-world URLs, from the 100 most visited websites, Wikipedia, the files of a Linux system and a URL
//! shortener's tests, through validation, decoding in one pass and after validation, normalization, the IRI mappings,
//! encoders and form parsing, against `percent-encoding` and `form_urlencoded` where they overlap.

#[path = "support/escapes.rs"]
mod escapes;
#[path = "support/sets.rs"]
mod sets;

use escapes::first_bad_escape;
use pct::{Pct, form, rfc3986, rfc3987, whatwg};
use percent_encoding::{percent_decode, utf8_percent_encode};
use sets::NOT_UNRESERVED;
use std::fs;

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
        if let Some((_, query)) = url.split_once('?') {
            let query = query.split_once('#').map_or(query, |(query, _)| query);
            let ours: Vec<(String, String)> = form::parse(query.as_bytes())
                .map(|(name, value)| (name.decode_utf8_lossy().into_owned(), value.decode_utf8_lossy().into_owned()))
                .collect();
            let theirs: Vec<(String, String)> = form_urlencoded::parse(query.as_bytes())
                .map(|(name, value)| (name.into_owned(), value.into_owned()))
                .collect();
            assert_eq!(ours, theirs, "{url}");
        }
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
