//! How do I replace the `percent-encoding` crate?
//!
//! An `AsciiSet` lists the characters to escape, and a `Set` lists the ones that stay. If you have a set of your own,
//! add the same characters to an empty `Set` and call `complement`.
//!
//! An `Encoder` escapes `%` by default. A set made from `CONTROLS` escapes it only if you add it, so without that, you
//! need `Percent::Keep`.

use pct::{Encoder, Percent, Set, rfc3986};
use percent_encoding::{AsciiSet, CONTROLS, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use std::error::Error;

/// A set for `percent-encoding`, from its documentation.
const OLD_FRAGMENT: &AsciiSet = &CONTROLS.add(b' ').add(b'"').add(b'<').add(b'>').add(b'`');

/// The same set for `pct`. The first two calls add what `CONTROLS` has.
const NEW_FRAGMENT: Encoder = Set::EMPTY
    .add_range(0x00, 0x1F)
    .add(0x7F)
    .union(Set::from_ascii(b" \"<>`"))
    .complement()
    .encoder()
    .with_percent(Percent::Keep);

/// The characters that `NON_ALPHANUMERIC` leaves alone.
const ALPHANUMERIC: Encoder = Set::EMPTY.add_range(b'0', b'9').add_range(b'A', b'Z').add_range(b'a', b'z').encoder();

fn main() -> Result<(), Box<dyn Error>> {
    for text in ["rust & simd", "50% <off>", "a%20b", "café\n"] {
        assert_eq!(NEW_FRAGMENT.encode(text).to_string(), utf8_percent_encode(text, OLD_FRAGMENT).to_string());
        assert_eq!(ALPHANUMERIC.encode(text).to_string(), utf8_percent_encode(text, NON_ALPHANUMERIC).to_string());
        assert_eq!(pct::decode_lenient(text).into_utf8()?, percent_decode_str(text).decode_utf8()?);
    }

    // `NON_ALPHANUMERIC` also escapes `-`, `.`, `_` and `~`. A URI never needs that, and this set leaves them alone.
    assert_eq!(rfc3986::UNRESERVED.encoder().encode("report-2026.pdf").to_string(), "report-2026.pdf");

    // `decode` returns an error for a bad escape, where `decode_lenient` and `percent-encoding` keep it.
    assert!(pct::decode("100%").is_err());
    Ok(())
}
