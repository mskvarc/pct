<h1 align="center">pct</h1>

<p align="center">
  <strong>Exact percent-encoding for Rust.</strong><br>
  Encodes, validates, decodes, normalizes and compares the percent-encoded text of URIs, IRIs, URLs, HTML forms and HTTP header fields, with SIMD kernels on AArch64, x86 and WebAssembly. It is <code>no_std</code> and panic-free, and its default build depends only on <code>memchr</code>.
</p>

<p align="center">
  <a href="#overview">Overview</a> ·
  <a href="#usage">Usage</a> ·
  <a href="#features">Features</a> ·
  <a href="#correctness">Correctness</a> ·
  <a href="#scope">Scope</a> ·
  <a href="#licence">Licence</a>
</p>

<p align="center">
  <a href="https://crates.io/crates/pct"><img alt="crates.io" src="https://img.shields.io/crates/v/pct"></a>
  <a href="https://docs.rs/pct"><img alt="docs.rs" src="https://img.shields.io/docsrs/pct"></a>
  <a href="#licence"><img alt="licence: MIT OR Apache-2.0" src="https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0-blue"></a>
  <img alt="msrv: 1.89" src="https://img.shields.io/badge/msrv-1.89-orange">
</p>

<p align="center">
  <a href="https://github.com/mskvarc/pct/actions/workflows/tests.yaml"><img alt="tests" src="https://github.com/mskvarc/pct/actions/workflows/tests.yaml/badge.svg"></a>
  <a href="https://github.com/mskvarc/pct/actions/workflows/clippy.yaml"><img alt="clippy" src="https://github.com/mskvarc/pct/actions/workflows/clippy.yaml/badge.svg"></a>
  <a href="https://github.com/mskvarc/pct/actions/workflows/miri.yaml"><img alt="miri" src="https://github.com/mskvarc/pct/actions/workflows/miri.yaml/badge.svg"></a>
  <a href="https://github.com/mskvarc/pct/actions/workflows/deny.yaml"><img alt="deny" src="https://github.com/mskvarc/pct/actions/workflows/deny.yaml/badge.svg"></a>
</p>

---

## Overview

Percent-encoding writes a byte as `%` and two hex digits where the byte may not appear as it is. Protocols differ in which characters stay as they are, in the case of the hex digits, and in what happens to a `%` or a space already in the text. `pct` makes each of these choices explicit.

- A `Set` holds the characters that stay as they are, as a constant with union, intersection and complement. The crate has the sets of RFC 3986, RFC 3987, RFC 8141, the WHATWG URL Standard, RFC 9110 and RFC 8187.
- An `Encoder` adds the hex case, the handling of `%` and the spelling of a space. It writes through `Display`, into a `Cow` that borrows text that needs no escape, or into a caller's buffer.
- `Pct` and `PctBuf` are to percent-encoded text what `str` and `String` are to UTF-8. Text is checked once, and then decoded, split and compared without another check. An escape stands for any octet, so decoding gives bytes.
- `==` on a `Pct` compares the encoded text. RFC 3986 normalization and equality of the decoded octets are separate methods and map keys.
- `form` reads and writes HTML forms and URL query strings (`application/x-www-form-urlencoded`). With the `serde` feature it reads them into your own types, with lists from repeated names.
- The crate also implements RFC 8187 extended parameter values, RFC 2231 MIME continuations, RFC 9651 Display Strings, RFC 8141 URN components, and the RFC 3987 mappings between IRIs and URIs.
- The scanners use NEON on AArch64, SSE2, SSSE3 and AVX2 on x86, and SIMD128 on WebAssembly, with a portable path for every other target.

## Usage

```sh
cargo add pct
```

Encode text with the set of the place it goes to. The result borrows the input when nothing needs escaping.

```rust
use pct::{rfc3986, whatwg};
use std::borrow::Cow;

fn main() {
    let segment = rfc3986::SEGMENT.encoder().encode("2026/12 report.pdf");
    assert_eq!(segment.to_string(), "2026%2F12%20report.pdf");

    let value = whatwg::COMPONENT.encode("rust & simd");
    assert_eq!(value.to_string(), "rust%20%26%20simd");

    let unchanged = rfc3986::SEGMENT.encoder().encode("report.pdf").into_cow();
    assert!(matches!(unchanged, Cow::Borrowed("report.pdf")));
}
```

A set of your own is a constant built from the crate's sets. This one keeps what an RFC 3986 query keeps except `=`, `&` and `+`, which suits the names and values in a query. An encoder can write into a caller's buffer without allocating, and a `Pct` can decode into one.

```rust
use pct::{Encoder, Pct, Set, rfc3986};

const QUERY_PART: Set = rfc3986::QUERY.remove(b'=').remove(b'&').remove(b'+');
const QUERY_PART_ENCODER: Encoder = QUERY_PART.encoder();

fn main() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(QUERY_PART_ENCODER.encode("a=b&c+d e/f?").to_string(), "a%3Db%26c%2Bd%20e/f?");

    let mut buffer = [0; 64];
    let len = QUERY_PART_ENCODER.encode_to_slice("naïve café", &mut buffer)?;
    assert_eq!(&buffer[..len], b"na%C3%AFve%20caf%C3%A9");

    let len = Pct::new("na%C3%AFve")?.decode_to_slice(&mut buffer)?;
    assert_eq!(&buffer[..len], "naïve".as_bytes());
    Ok(())
}
```

`pct::decode` decodes text that was never checked, strictly and in one pass, and fails at the first bad escape. `Pct::new` checks text once, and its error gives the reason and the byte offset of the first defect. Decoding gives bytes, and UTF-8 text is a checked view of them.

```rust
use pct::Pct;

fn main() -> Result<(), pct::Error> {
    assert_eq!(&*pct::decode("caf%C3%A9")?, "café".as_bytes());

    let name = Pct::new("caf%C3%A9%FF")?;
    assert_eq!(&*name.decode(), b"caf\xC3\xA9\xFF");
    assert_eq!(name.decode_utf8_lossy(), "café\u{FFFD}");
    assert!(name.decode_utf8().is_err());

    let error = Pct::new("100%").err();
    assert_eq!(error.map(|error| error.to_string()), Some(String::from("`%` not followed by two hex digits at byte 3")));
    Ok(())
}
```

`==` compares the encoded text. Every other equivalence has a name, as a method or as a map key. RFC 3986 normalization decodes the unreserved characters and uppercases the hex digits, and keeps `%2F` apart from `/`.

```rust
use pct::{NormalizedKey, Pct};
use std::collections::HashSet;

fn main() -> Result<(), pct::Error> {
    let (a, b) = (Pct::new("/%7euser/caf%c3%a9")?, Pct::new("/~user/caf%C3%A9")?);
    assert!(a != b && a.eq_normalized(b));
    assert_eq!(a.normalize().as_str(), "/~user/caf%C3%A9");

    let paths: HashSet<NormalizedKey<&Pct>> = [a, b].into_iter().map(NormalizedKey::new).collect();
    assert_eq!(paths.len(), 1);

    let (escaped, plain) = (Pct::new("a%2Fb")?, Pct::new("a/b")?);
    assert!(!escaped.eq_normalized(plain) && escaped.eq_decoded(plain));
    Ok(())
}
```

A form is serialized with `+` for a space. Parsing gives fields that keep their raw bytes and decode when asked.

```rust
use pct::form::{self, Serializer};
use std::borrow::Cow;

fn main() {
    let mut query = String::new();
    Serializer::new(&mut query).extend_pairs([("q", "rust & simd"), ("page", "2")]);
    assert_eq!(query, "q=rust+%26+simd&page=2");

    let first = form::parse(&query).next().map(|(name, value)| (name.decode_utf8_lossy(), value.decode_utf8_lossy()));
    assert_eq!(first, Some((Cow::from("q"), Cow::from("rust & simd"))));
}
```

With the `serde` feature, `form::from_str` reads a form or a query string into a typed value. It reads the pairs that `form::parse` gives, so a check of the names and a typed read never see the same bytes differently. A number is parsed after its escapes are decoded, and a list takes every value of its name. Text is borrowed when it needs no decoding and owned when it does. A `Cow<str>` holds either, and a `&str` member refuses text that needed decoding.

```rust
use pct::form;
use serde::Deserialize;
use std::borrow::Cow;

#[derive(Debug, PartialEq, Deserialize)]
struct Search<'a> {
    #[serde(borrow)]
    q: Cow<'a, str>,
    #[serde(default)]
    tag: Vec<String>,
    page: Option<u32>,
}

fn main() -> Result<(), form::DeserializeError> {
    let search: Search<'_> = form::from_str("q=simd&tag=rust+%26+c&page=2&tag=no_std")?;
    assert_eq!(search, Search { q: "simd".into(), tag: vec!["rust & c".into(), "no_std".into()], page: Some(2) });
    assert!(matches!(search.q, Cow::Borrowed("simd")));

    let error = form::from_str::<Search<'_>>("q=simd&tag=&page=two").unwrap_err();
    assert_eq!(error.to_string(), "invalid digit found in string");
    assert_eq!(error.name(), Some("page"));
    Ok(())
}
```

With the `rfc8187` feature, `prefer` decodes the `filename*` parameter of a `Content-Disposition` header and picks it over `filename`, as RFC 8187 section 4.2 asks. `encode` writes an extended value in UTF-8.

```rust
use pct::rfc8187;

fn main() {
    let filename = rfc8187::prefer(Some("EURO rates.pdf"), Some("UTF-8''%e2%82%ac%20rates.pdf"));
    assert_eq!(filename.as_deref(), Some("€ rates.pdf"));
    assert_eq!(rfc8187::encode("naïve.txt", None).to_string(), "UTF-8''na%C3%AFve.txt");
}
```

The [examples](examples/) folder has three complete programs. `query_string` builds a URL query, parses it back and decodes request paths that were never validated. `normalize` compares URIs by their RFC 3986 normal form and maps between IRIs and URIs. `content_disposition` reads the file name of a `Content-Disposition` header from `filename*`, `filename` or RFC 2231 sections, and runs with `cargo run --example content_disposition --features rfc2231`.

## Features

The default feature is `std`. With default features off, the crate still validates, builds sets, encodes through `Display` and `encode_to_slice`, decodes lazily and through `decode_to_slice`, and serializes Display Strings, all on caller buffers.

| Feature | Default | Enables |
|---|---|---|
| `std` | yes | Runtime detection of SSSE3, AVX2 and POPCNT on x86, and `alloc` |
| `alloc` | yes | `PctBuf`, the `Cow` results, normalization into new strings, and the `form` module |
| `rfc8187` | no | The `rfc8187` module, with language tags parsed by `endonym` |
| `rfc2231` | no | The `rfc2231` module, and `rfc8187` |
| `encoding_rs` | no | Legacy charsets, for WHATWG percent-encode after encoding, forms and RFC 8187 values |
| `serde` | no | `Serialize` and `Deserialize` for `Pct`, borrowed or boxed, and `PctBuf`, validating on input; and with `alloc`, `form::from_str`, which reads a form or a query string into a typed value |

`pct` needs Rust 1.89 or later. Raising that is a minor release, never a patch release.

## Correctness

- No input makes any function panic.
- `unsafe` is denied except in the vector code, where output goes to memory that is not initialised yet, in the pointer casts between `str` and `Pct`, and where output that is known to be UTF-8 becomes text without a check.
- Each fast path is tested and fuzzed against a reference transcribed from its specification, and each SIMD backend against the scalar code.
- The conformance cases are the web-platform-tests for WHATWG URL and forms, the httpwg tests for Structured Fields, the greenbytes tc2231 cases for `Content-Disposition`, and the examples of each RFC.
- Typed reading of forms is tested against an independent implementation on generated forms, and its lists against the values that `form::parse` gives each name.
- The tests run on AArch64, x86_64, i686, big-endian s390x and WebAssembly. Miri runs the portable paths.

## Scope

`pct` is the percent-encoding layer under URI, URL and HTTP libraries. It does not split URIs, URLs or header fields into their parts, and it does not process host names or IP addresses. Libraries that do can call `pct` for each component. RFC 2047 encoded-words such as `=?utf-8?Q?...?=` are a different encoding and out of scope. Typed reading takes a form as a flat list of pairs. A list holds the values of one repeated name, and a name such as `a[b]` is a name like any other, not a path into a nested value.

## Upgrading from 4.x

5.0 is a new design, and no 4.x code compiles against it unchanged. `PctStr` and `PctString` are now `Pct` and `PctBuf`, `==` compares the encoded text where 4.x compared the decoded text, escapes may decode to any octet, and the `Set` and `Encoder` values replace the `Encoder` trait. The [changelog](CHANGELOG.md) maps each 4.x item to its replacement.

## Documentation

The API reference is on [docs.rs](https://docs.rs/pct). The [contributing guide](CONTRIBUTING.md) covers the setup and the checks a pull request must pass.

## Community

Report bugs and suggest features in [issues](https://github.com/mskvarc/pct/issues), and ask questions in [discussions](https://github.com/mskvarc/pct/discussions). Report a vulnerability privately, as the [security policy](SECURITY.md) describes. Everyone who takes part follows the [Code of Conduct](CODE_OF_CONDUCT.md).

## Licence

Licensed under either of the [Apache License, Version 2.0](LICENSE-APACHE.md) or the [MIT licence](LICENSE-MIT.md), at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
