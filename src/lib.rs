//! Percent-encoding for URIs, IRIs, URLs, HTML forms and HTTP.
//!
//! The crate owns four things:
//!
//! - Character classes, [`Set`]: which characters may appear unescaped in a given place, from RFC 3986, RFC 3987,
//!   WHATWG URL and HTTP.
//! - Writing escapes, [`Encoder`]: a set, the hex case, the fate of `%` and the spelling of a space, which are exactly
//!   where the protocols differ.
//! - Validated strings, [`Pct`] and [`PctBuf`]: text in which every `%` starts an escape, checked once, then decoded,
//!   compared, normalized and split without being checked again.
//! - The protocol encodings built on them: RFC 8187 extended parameter values, RFC 2231 MIME continuations,
//!   `application/x-www-form-urlencoded`, RFC 9651 Display Strings, RFC 8141 URN components, and the IRI and URI
//!   mappings.
//!
//! Escapes stand for octets, any octet, so decoding gives bytes and UTF-8 text is a checked view. `==` on a `Pct` is
//! identity of the encoded text; RFC 3986 normalization and decoded equality are explicit.
//!
//! ```
//! use pct::{Pct, PctBuf, pct, rfc3986, whatwg};
//!
//! assert_eq!(
//!     rfc3986::SEGMENT.encoder().encode("a/b c").to_string(),
//!     "a%2Fb%20c"
//! );
//!
//! let s = Pct::new("caf%C3%A9%FF")?;
//! assert_eq!(&*s.decode(), b"caf\xC3\xA9\xFF");
//! assert_eq!(s.decode_utf8_lossy(), "café\u{FFFD}");
//!
//! let (a, b) = (Pct::new("%7euser")?, Pct::new("~user")?);
//! assert!(a != b && a.eq_normalized(b));
//!
//! let mut query = PctBuf::new();
//! query.push_encoded("q", &whatwg::COMPONENT);
//! query.push_pct(pct!("="));
//! query.push_encoded("rust & simd", &whatwg::COMPONENT);
//! assert_eq!(query.as_str(), "q=rust%20%26%20simd");
//! # Ok::<(), pct::Error>(())
//! ```
//!
//! # Features
//!
//! - `std` (default): runtime detection of SSSE3, AVX2 and POPCNT on x86; implies `alloc`.
//! - `alloc`: [`PctBuf`], the `Cow` results, normalization into new strings, and the [`form`] module.
//! - `rfc8187`: the `rfc8187` module, with language tags parsed by `endonym`.
//! - `rfc2231`: the `rfc2231` module; implies `rfc8187`.
//! - `encoding_rs`: RFC 8187 values in other charsets, and WHATWG "percent-encode after encoding" for legacy form
//!   charsets.
//! - `serde`: `Serialize` and `Deserialize` for [`Pct`], borrowed or boxed, and [`PctBuf`], validating on input; and
//!   with `alloc`, [`form::from_str`], which reads a form into a typed value.
//!
//! Without `alloc`, validation, sets, encoders with `Display` and [`Encoder::encode_to_slice`], [`Pct::decoded_bytes`],
//! [`Pct::decode_to_slice`] and Display String serialization all work on caller-provided buffers.
#![cfg_attr(not(test), no_std)]
#![cfg_attr(docsrs, feature(doc_cfg))]

#[cfg(any(feature = "alloc", test))]
extern crate alloc;
#[cfg(all(feature = "std", not(test)))]
extern crate std;

#[cfg(feature = "alloc")]
mod decode;
mod decode_lenient;
mod encoder;
mod equivalence;
mod error;
#[cfg(feature = "alloc")]
pub mod form;
#[cfg(pct_fuzzing)]
#[doc(hidden)]
pub mod fuzzing;
pub mod hex;
pub mod http;
#[cfg(all(any(test, pct_fuzzing), feature = "alloc"))]
mod oracle;
mod pct;
#[cfg(feature = "rfc2231")]
pub mod rfc2231;
pub mod rfc3986;
pub mod rfc3987;
pub mod rfc8141;
#[cfg(feature = "rfc8187")]
pub mod rfc8187;
pub mod rfc9651;
mod scan;
mod set;
mod utf8;
pub mod whatwg;

#[cfg(feature = "alloc")]
pub use crate::{decode::decode, pct::PctBuf};
pub use crate::{
    decode_lenient::{DecodeLenient, decode_lenient},
    encoder::{Encoded, Encoder, HexCase, Percent, Space},
    equivalence::{AsciiCase, DecodedKey, NormalizedBytes, NormalizedKey, Normalizer},
    error::{BufferTooSmall, Error, ErrorKind, Rejected},
    pct::{DecodedBytes, Pct, Split},
    set::{NonAscii, Set},
};

/// The examples of the README, compiled and run as documentation tests. One uses the `rfc8187` module and one reads a
/// form with serde, so they run only with those features.
#[cfg(all(doctest, feature = "rfc8187", feature = "serde"))]
#[doc = include_str!("../README.md")]
struct ReadmeExamples;
