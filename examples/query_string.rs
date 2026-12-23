//! Builds a URL query from name-value pairs, parses it back, percent-decodes a path segment, and decodes request paths
//! that were never validated, in one pass that rejects a `%` that starts no escape.

use pct::{
    Pct,
    form::{self, Serializer},
    rfc3986,
};
use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let mut query = String::new();
    Serializer::new(&mut query).extend_pairs([("q", "rust & simd"), ("lang", "sl"), ("page", "2")]);
    println!("query: {query}");

    for (name, value) in form::parse(query.as_bytes()) {
        println!("  {} = {}", name.decode_utf8_lossy(), value.decode_utf8_lossy());
    }

    let segment = rfc3986::SEGMENT.encoder().encode("2026/12 report.pdf").to_string();
    println!("segment: {segment}");
    println!("decoded: {}", Pct::new_in(&segment, &rfc3986::SEGMENT)?.decode_utf8()?);

    for path in ["/files/caf%C3%A9%20menu.pdf", "/files/100%.pdf"] {
        match pct::decode(path) {
            Ok(decoded) => println!("path {path}: {}", String::from_utf8_lossy(&decoded)),
            Err(error) => println!("path {path} rejected: {error}"),
        }
    }
    Ok(())
}
