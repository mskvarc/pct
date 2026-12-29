//! How do I encode text that may already have escapes?
//!
//! A link from a web page or a log is often encoded only in part. `Percent::KeepEscapes` keeps the escapes it has and
//! encodes the rest, and doing it twice changes nothing.
//!
//! Don't use it for text that was never encoded, such as a file name. There `%20` is what someone typed, and it would
//! come back as a space.

use pct::{Encoder, Percent, rfc3986};
use std::error::Error;

/// Everything that a complete URI can hold, with the escapes that are there kept.
const LINK: Encoder = rfc3986::RESERVED.union(rfc3986::UNRESERVED).encoder().with_percent(Percent::KeepEscapes);

fn main() -> Result<(), Box<dyn Error>> {
    let link = LINK.encode("https://example.com/my files/a%20b.pdf?off=50%").to_string();
    assert_eq!(link, "https://example.com/my%20files/a%20b.pdf?off=50%25");
    assert_eq!(LINK.encode(&link).to_string(), link);
    println!("{link}");

    // This is the name of a file, so its `%20` is text.
    let name = "save%20as.txt";
    let right = rfc3986::SEGMENT.encoder().encode(name).to_string();
    assert_eq!(right, "save%2520as.txt");
    assert_eq!(&*pct::decode(&right)?, name.as_bytes());

    let wrong = LINK.encode(name).to_string();
    assert_eq!(&*pct::decode(&wrong)?, b"save as.txt");
    Ok(())
}
