//! Validation, decoding, normalization, encoding and the IRI mappings against the specification oracle, and `Pct` and
//! `PctBuf` through serde and JSON.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pct::{Pct, PctBuf, fuzzing};
use std::{borrow::Cow, str};

fuzz_target!(|data: &[u8]| {
    fuzzing::strings(data);
    json(data);
});

/// `Pct` and `PctBuf` through serde and JSON. A JSON string deserializes exactly when its text is valid percent-encoded
/// text, to that text, as a `&Pct` too when JSON wrote it without an escape; and valid text serializes as the JSON
/// string of its text, which deserializes back to it.
fn json(data: &[u8]) {
    let text = serde_json::from_slice::<String>(data).ok();
    let valid = text.as_deref().and_then(|text| Pct::new(text).ok());
    assert_eq!(serde_json::from_slice::<PctBuf>(data).ok().as_deref(), valid);
    assert_eq!(serde_json::from_slice::<Box<Pct>>(data).ok().as_deref(), valid);
    assert_eq!(serde_json::from_slice::<Cow<'_, Pct>>(data).ok().as_deref(), valid);
    if let Ok(borrowed) = serde_json::from_slice::<&Pct>(data) {
        assert_eq!(Some(borrowed), valid);
    }
    let Some(pct) = str::from_utf8(data).ok().and_then(|text| Pct::new(text).ok()) else {
        return;
    };
    // A `str` always serializes, so the early return never happens.
    let Ok(json) = serde_json::to_string(pct.as_str()) else {
        return;
    };
    assert_eq!(serde_json::to_string(pct).ok().as_ref(), Some(&json));
    assert_eq!(serde_json::to_string(&PctBuf::from(pct)).ok().as_ref(), Some(&json));
    assert_eq!(serde_json::from_str::<PctBuf>(&json).ok().as_deref(), Some(pct));
    if json.len() == pct.as_str().len() + 2 {
        assert_eq!(serde_json::from_str::<&Pct>(&json).ok(), Some(pct));
    }
}
