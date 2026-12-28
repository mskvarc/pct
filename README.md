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
  <a href="#benchmarks">Benchmarks</a> ·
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
- `unsafe` is denied except in the vector code, where output goes to memory that is not initialised yet, in the pointer casts between `str` and `Pct`, and where bytes that are known to be UTF-8 become text without a check.
- Each fast path is tested and fuzzed against a reference transcribed from its specification, and each SIMD backend against the scalar code.
- The conformance cases are the web-platform-tests for WHATWG URL and forms, the httpwg tests for Structured Fields, the greenbytes tc2231 cases for `Content-Disposition`, and the examples of each RFC.
- Typed reading of forms is tested against an independent implementation on generated forms, and its lists against the values that `form::parse` gives each name.
- The tests run on AArch64, x86_64, i686, big-endian s390x and WebAssembly. Miri runs the portable paths and the SSE2, SSSE3 and AVX2 kernels.

## Benchmarks

`pct` was timed beside the other libraries that do the same work, on real and on generated text. The table has the main operations on real lists: the path segments, names and values inside the URLs of popular sites, the whole URLs, their query strings, and the same parts of two lists that were kept apart while the code was tuned, one from a web crawl and one of IRIs beyond ASCII. Each figure is the time of the fastest other library divided by the time of `pct`, so above 1 `pct` is faster. It is the geometric mean over the lists, with the lowest and the highest list in brackets.

| Operation | Inputs | Apple M3 Max | Intel Core i5-8250U |
|---|---|---|---|
| Encode into a new `String` | 4 real | **1.65**\* (1.21 to 2.49) Boost.URL 1.93.0 | **1.68**\* (1.33 to 2.18) curl 8.24.0 |
| Encode, borrowed where nothing changes | 4 real | **4.94**\* (3.42 to 8.21) percent-encoding 2.3.2 | **3.42**\* (1.99 to 6.22) percent-encoding 2.3.2 |
| Encode at the end of a `String` | 4 real | **4.09**\* (2.74 to 6.23) urlencoding 2.1.3 | **3.00** (2.06 to 4.30) percent-encoding 2.3.2 |
| Encode into a slice | 4 real | **2.19**\* (1.98 to 2.41) URI-Encode-C | **1.46**\* (1.27 to 1.78) URI-Encode-C |
| Check the escapes, `Pct::new` | 5 real | **3.87**\* (2.92 to 5.67) parse-net 0.10.0 | **2.55**\* (1.86 to 3.96) parse-net 0.10.0 |
| Check and decode, `pct::decode` | 5 real | **3.33** (2.42 to 4.21) urldecoder 3.0.0 | **2.58** (1.78 to 3.10) urldecoder 3.0.0 |
| Decode, invalid escapes kept | 5 real | **2.98**\* (2.26 to 4.30) urlencoding 2.1.3 | **2.29**\* (2.03 to 2.49) urlencoding 2.1.3 |
| Decode to text, invalid escapes kept | 5 real | **1.64**\* (0.92 to 2.22) urlencoding 2.1.3 | **1.13**\* (0.50 to 1.78) urlencoding 2.1.3 |
| Read a form and decode its pairs | 2 real | **2.78** (2.50 to 3.09) sorug 0.6.7 (WHATWG) | **2.66** (2.57 to 2.74) sorug 0.6.7 (WHATWG) |
| Read a form into a map | 2 real | **1.71** (1.62 to 1.81) serde_urlencoded 0.7.1 | **1.72** (1.62 to 1.82) serde_urlencoded 0.7.1 |
| Write a form | 2 real | **4.67** (4.10 to 5.31) form_urlencoded 1.2.3 | **2.69** (2.26 to 3.20) form_urlencoded 1.2.3 |

The list that decoding to text loses, with 0.92 on the M3 Max and 0.50 on the i5-8250U, holds the short components of IRIs beyond ASCII.

A star marks an operation with an input on which another library is more than 5% faster. Of all operations that were timed, the ones outside the table included, there is no such input for 5 of 16 on the M3 Max, where `pct` is the fastest of the libraries tested on every input, and for 2 more, where it is the fastest or within 5% of it. On the i5-8250U these are 4 of 16 and 2. That holds for these two CPUs, these inputs and these versions.

The next figures count every input of every operation, with pct 4.1.0 as one of the other libraries. On the Apple M3 Max `pct` is more than 5% faster than all of them on 662 of 707 inputs, within 5% of the fastest on 26 and slower on 19. On the Intel Core i5-8250U `pct` is more than 5% faster than all of them on 639 of 707 inputs, within 5% of the fastest on 31 and slower on 37. The table has all inputs where it is slower. Those of the two CPUs stand together, and the number in brackets says how many they are on each.

| Operation | Faster library | Inputs | Apple M3 Max | Intel Core i5-8250U |
|---|---|---|--:|--:|
| Encode into a slice | URI-Encode-C | plain text of up to 4 bytes; text beyond ASCII of 24 bytes; text with 100% escaped of 24 bytes; text with 5% escaped of 8 and 12 bytes | 0.74 to 0.93 (2) | 0.43 to 0.90 (10) |
| Decode to text, invalid escapes kept | urlencoding 2.1.3 | a list kept apart; plain text of up to 4 bytes | 0.70 to 0.92 (3) | 0.50 to 0.92 (4) |
| Decode at the end of a vector, invalid escapes kept | URI-Encode-C | plain text of 1 and 2 bytes | – | 0.53 to 0.72 (2) |
| Decode at the end of a vector, invalid escapes kept | urldecoder 3.0.0 | plain text of 48, 64, 128 and 256 bytes | 0.62 to 0.91 (3) | 0.74 to 0.88 (4) |
| Encode into a new `String` | Boost.URL 1.93.0 | plain text of up to 8 bytes | 0.64 to 0.93 (4) | – |
| Check the escapes | parse-net 0.10.0 | plain text of 1 byte | 0.88 (1) | 0.64 (1) |
| Encode, borrowed where nothing changes | percent-encoding 2.3.2 | plain text of up to 4 bytes | 0.65 to 0.69 (2) | 0.73 to 0.88 (3) |
| Check the escapes | Boost.URL 1.93.0 | plain text of 2 bytes | – | 0.76 (1) |
| Check and decode into a slice | parse-net 0.10.0 | plain text of 1 byte | – | 0.78 (1) |
| Decode, invalid escapes kept | urlencoding 2.1.3 | plain text of 1 byte | 0.79 (1) | 0.90 (1) |
| Check a query, its escapes and characters | fluent-uri 0.4.1 | text beyond ASCII of 24 bytes; plain text of up to 4 bytes; text with 5% escaped of 8 bytes | 0.95 (1) | 0.79 to 0.92 (4) |
| Decode into a new vector, invalid escapes kept | percent-encoding 2.3.2 | plain text of 1 and 2 bytes | – | 0.79 to 0.85 (2) |
| Encode into a new `String` | percent-encoding 2.3.2 | plain text of up to 4 bytes | – | 0.83 to 0.94 (3) |
| Decode at the end of a vector, invalid escapes kept | percent-encoding 2.3.2 | plain text of 1 byte | 0.86 (1) | – |
| Encode at the end of a `String` | urlencoding 2.1.3 | plain text of 1 byte | 0.90 (1) | – |
| Decode into a new vector, invalid escapes kept | curl 8.24.0 | text with 1% escaped of 256 bytes | – | 0.93 (1) |

The conditions:

- The other libraries are Boost.URL 1.93.0, curl 8.24.0, fluent-uri 0.4.1, form_urlencoded 1.2.3, parse-net 0.10.0, percent-encoding 2.3.2, serde-querystring 0.3.0, serde_html_form 0.4.2, serde_qs 1.1.3, serde_urlencoded 0.7.1, sorug 0.6.7 (WHATWG), URI-Encode-C, uriparser 1.0.3, urldecoder 3.0.0 and urlencoding 2.1.3. StringZilla, which also encodes and decodes with vector instructions, was not measured.
- sorug, marked WHATWG, reads forms by the URL Standard of browsers, as `pct::form` does.
- Every library encodes with the `unreserved` set of RFC 3986, the one set that all of them have.
- The Intel CPU runs at a fixed 1.6 GHz without turbo, which makes its memory look faster than it is at full clock. In one pass with turbo on, the mean over all operations was 1.94 in place of 2.01.
- The Rust code is built with rustc 1.101.0, fat LTO, one codegen unit and no flags for the CPU, so each library uses the vector instructions that it finds at run time. The C and C++ libraries are built with `-O3 -DNDEBUG`, on Intel also with `-march=x86-64-v3`. Their time includes the call from Rust, 0.8 ns on the M3 Max and 3.8 ns on the i5-8250U, which weighs on the shortest text.
- `pct` chooses between AVX2, SSSE3 and SSE2 at run time. With all operations taken together, the fastest other library on each input takes 2.01 times as long as `pct` at AVX2, 1.91 times with `pct` held to SSSE3 and 1.58 times with `pct` held to SSE2. The mean over the lists falls below 1 for no operation at SSSE3 and for "Encode into a slice" (0.82), "Encode into a new `String`" (0.99) and "Check a query, its escapes and characters" (0.99) at SSE2. This is the same i5-8250U with `pct` held to a level, the others keep AVX2, and no older CPU was measured.
- Each figure is the median of 4 passes with 10 samples of 5 ms on the M3 Max and of 8 passes with 12 samples of 6 ms on the i5-8250U. Every pass on the i5-8250U has the functions of the program in another order. Two builds of the same code differ by 0.3% in the median and by less than 4.4% in nine of ten cases on the M3 Max, and by 0.3% in the median and by less than 2.2% in nine of ten cases on the i5-8250U. On the M3 Max the system was indexing files in the background, and small programs of their own gave times up to 14% away from the ones here. So a figure close to 1 for a call of a few nanoseconds is uncertain.
- Text that one library refuses, or that it answers in another way, is left out for all of them. That happened in 19 of 707 pairs of an operation and a list. The most, 41% of the inputs, left "Check a query, its escapes and characters" on a list kept apart.
- Measured on 28 December 2026 with `pct` at commit `0d28d64`. The figures for SSE2 were taken just before that level began to zero two small buffers, which adds a few percent to the time of most short text.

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
