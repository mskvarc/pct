//! How do I build a URL from text that a user typed?
//!
//! Encode each piece for its place, and join the pieces afterwards. If you join them first, a `/` or a `&` that the
//! user typed looks like a separator, and no encoder can tell the difference any more.
//!
//! Encoding doesn't help against `.` and `..`, because an escaped dot means the same as a dot. Browsers and servers read
//! them as "this folder" and "the folder above", so refuse them.

use pct::{form::Serializer, rfc3986};

/// Appends `/` and `text` as one segment of a path. Returns `false` if `text` is `.` or `..`.
fn push_segment(url: &mut String, text: &str) -> bool {
    if rfc3986::dot_segment(text).is_some() {
        return false;
    }
    url.push('/');
    rfc3986::SEGMENT.encoder().encode_into(text, url);
    true
}

fn main() {
    let mut url = String::from("https://example.com");

    // `SEGMENT` escapes the `/`, so "Q3/Q4" stays one segment.
    assert!(push_segment(&mut url, "Q3/Q4 reports"));
    assert!(push_segment(&mut url, "50% off?.pdf"));
    assert!(!push_segment(&mut url, ".."));

    url.push('?');
    Serializer::for_suffix(&mut url).append_pair("q", "rust & simd").append_pair("page", "2");

    assert_eq!(url, "https://example.com/Q3%2FQ4%20reports/50%25%20off%3F.pdf?q=rust+%26+simd&page=2");
    println!("{url}");
}
