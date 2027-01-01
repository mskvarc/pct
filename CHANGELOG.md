# Changelog

## [5.1.2](https://github.com/mskvarc/pct/compare/v5.1.1...v5.1.2) - 2027-01-01

### Changes

#### 🧹 Chores

- update dependencies

## [5.1.1](https://github.com/mskvarc/pct/compare/v5.1.0...v5.1.1) - 2026-12-29

### Changes

#### ⚡ Performance

- **scan:** drop a length branch for 4 to 15 bytes on x86
- **encode:** load the lengths of escapes on their own
- **decode:** keep one compare for a percent sign
- **scan:** test a single byte without a vector
- **decode:** keep the sse2 decoders out of line
- **form:** hand plain fields to serde directly
- **scan:** scan and copy short text in one call
- **scan:** scan and write by vectors on sse2
- **pct:** read plain and short text once
- **form:** chain the pairs of a name by one sort
- **pct:** check members and escapes apart
- **scan:** work 32 bytes a step, in place

#### 🔧 Refactor

- split large files and share duplicated helpers

#### 📚 Documentation

- rewrite the readme and add three reference pages
- add benchmarks beside other libraries

#### 📦 Dependencies

- bump cc from 1.15.0 to 1.16.0 in /fuzz
- bump proc-macro2 from 1.0.107 to 1.0.108 in /fuzz

#### 👷 CI

- bump taiki-e/install-action from 2.91.6 to 2.91.9
- run the i686 miri job without 32-bit c headers

#### 🧹 Chores

- refresh lockfiles

## [5.1.0](https://github.com/mskvarc/pct/compare/v5.0.1...v5.1.0) - 2026-12-26

### Highlights

`pct` 5.1 reads query strings and HTML forms straight into your own types. Turn on the `serde` feature and call `form::from_str`.

```rust
use pct::form;
use serde::Deserialize;

#[derive(Deserialize)]
struct Search {
    q: String,
    page: Option<u32>,
    #[serde(default)]
    tag: Vec<String>,
}

let search: Search = form::from_str("q=rust+%26+simd&page=2&tag=fast&tag=no_std")?;
```

### Changes

#### 🚀 Features

- **form:** read repeated names as lists
- **form:** deserialize forms with serde

#### ⚡ Performance

- **form:** split forms with byte masks

#### 📚 Documentation

- improve crate description

#### 🧪 Tests

- **form:** check forms against real and hostile corpora

## [5.0.1](https://github.com/mskvarc/pct/compare/v5.0.0...v5.0.1) - 2026-12-26

### Changes

#### 🔧 Refactor

- replace `_fuzzing` feature with a cfg

#### 📚 Documentation

- **rfc8187:** remove rules of header parsers

#### 📦 Dependencies

- bump rust-toolchain to 1.101.0

#### 👷 CI

- bump taiki-e/install-action from 2.91.5 to 2.91.6

#### 🧹 Chores

- update dependencies

## [5.0.0](https://github.com/mskvarc/pct/releases/tag/v5.0.0) - 2026-12-23

### Highlights

`pct` 5.0 has a new API built on four types, `Set`, `Encoder`, `Pct` and `PctBuf`. It accepts every escape that RFC 3986 allows, and it adds forms, IRI mapping, URN components and HTTP header parameters.

- `Pct::new` accepts escapes that aren't UTF-8, such as `%FF`, which 4.x refused. `decode` returns bytes, and `decode_utf8` returns text or an error. If a string isn't valid, the error has the reason and the byte offset.
- The character sets of RFC 3986, RFC 3987, RFC 8141 and the HTTP header fields are constants, and you can derive your own from them, as in `rfc3986::QUERY.remove(b'&')`. An `Encoder` takes a set and decides the case of the hex digits, what to do with a `%` that is already in the text, and whether a space becomes `+`. The `whatwg` module has an encoder for each part of a URL.
- `==` on a `Pct` compares the text as written, so a map keyed by `Pct` works like one keyed by `str`. Use `NormalizedKey` if you want `/%7Euser` and `/~user` to be the same key. It keeps `%2F` apart from `/`. `DecodedKey` compares the decoded bytes.
- `form` reads and writes `application/x-www-form-urlencoded`, and `rfc3987` maps IRIs to URIs and back. `rfc8141` encodes URN components, and `rfc9651` reads and writes Display Strings.
- The `rfc8187` feature adds extended header parameters such as `filename*`. The `rfc2231` feature adds MIME continuations, which split a long parameter into sections.
- `pct::decode` decodes a string you haven't checked and stops at the first bad escape. `pct::decode_lenient` leaves bad escapes in the output, as the WHATWG URL Standard asks.
- SIMD works on stable Rust and doesn't need a feature. The crate has code for NEON on AArch64, SSE2, SSSE3 and AVX2 on x86, and SIMD128 on WebAssembly if you compile with it enabled. With `std`, it picks the x86 level at runtime.
- Sets, encoding, validation and decoding work without an allocator, on buffers you pass in. No input makes a function panic.

### Upgrade notes

`PctStr` is now `Pct` and `PctString` is now `PctBuf`, so 4.x code won't compile until you change it. After you rename the types, `==` and `len()` will compile again, but they mean something different.

- `==`, ordering and hashing compared the decoded text in 4.x. They now compare the encoded text. For the old behaviour, use `eq_decoded`, `cmp_decoded` and `hash_decoded`, or `DecodedKey` in a map.
- `len()` returned the number of decoded characters in 4.x. It now returns the length of the encoded text in bytes. The old number is `decode_utf8()?.chars().count()`, and `decoded_len()` is the number of decoded bytes.
- `decode()` returns `Cow<[u8]>`, because the decoded bytes may not be UTF-8. It used to return a `String`. For text, use `decode_utf8()`, which can fail, or `decode_utf8_lossy()`.
- The IRI sets now escape the bidirectional formatting characters (U+200E, U+200F and U+202A to U+202E), as RFC 3987 section 4.1 requires. Everything else the built-in encoders write is the same as in 4.x.
- `Encoder` used to be a trait that you could implement or pass a closure for. It is now a type, and you make one from a `Set`. A `Set` can hold any ASCII characters, but it treats non-ASCII characters by one of four `NonAscii` policies. If your closure picked single non-ASCII characters, 5.0 has no replacement for it.
- `new_unchecked` is gone. For a literal, use `pct!("a%20b")`, which the compiler checks. For anything else, use `Pct::new`.
- Remove the `memchr` and `simd` features from your manifest. `PctBuf` needs the `alloc` feature, where `PctString` needed `std`.
- The minimum supported Rust version is 1.89, up from 1.85.1.

This encodes a path segment in each version.

```rust
// 4.x
let segment = PctString::encode("a/b c".chars(), UriReserved::Path);

// 5.0
let segment = PctBuf::encode("a/b c", &rfc3986::SEGMENT.encoder());
```

The table has the other names that changed.

| 4.x | 5.0 |
|---|---|
| `PctStr::new(bytes)` | `Pct::from_bytes(bytes)`, or `Pct::new(text)` for a `&str` |
| `PctStr::validate(iter)` | `Pct::from_bytes(bytes).is_ok()` |
| `pct_str == "text"` | `pct.decode_utf8()? == "text"` |
| `chars()`, `bytes()` | `decode_utf8()?.chars()`, `decoded_bytes()` |
| `PctString::new(..)`, `from_string(..)` | `PctBuf::from_string(..)` |
| `PctString::encode(chars, e)`, `encode_bytes(text, e)` | `PctBuf::encode(text, &e)` |
| `as_pct_str()` | `as_pct()` |
| `into_bytes()` | `into_string().into_bytes()` |
| `UriReserved::{Any, Path, Query, Fragment}` | `rfc3986::{UNRESERVED, SEGMENT, QUERY, FRAGMENT}` |
| `IriReserved::{Any, Path, Query, Fragment}` | `rfc3987::{IUNRESERVED, ISEGMENT, IQUERY, IFRAGMENT}` |
| `bytes_rfc3986`, `eq_rfc3986`, `cmp_rfc3986`, `hash_rfc3986` | `normalized_bytes`, `eq_normalized`, `cmp_normalized`, `hash_normalized` |
| `rfc3986::chunks(text)` | `rfc3986::Chunks::new(text)` |
| `InvalidPctString<T>` | `Error`, or `Rejected<String>` when you passed in a `String` |

5.0 also has an `Encoder::encode_bytes`, but it takes octets and escapes every byte from `0x80` up. It doesn't replace the 4.x `encode_bytes`.

### Changes

#### 🚀 Features

- add percent-encoding for uris, iris and http

#### 🧹 Chores

- init

<!-- generated by git-cliff -->
