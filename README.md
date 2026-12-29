# `pct`

`pct` encodes, checks, decodes, normalises and compares percent-encoded text, in which an escape such as `%20` stands for one byte. URIs, IRIs, query strings, HTML forms and HTTP headers each escape different characters, and `pct` has the rules for each of them built in.

It works without the standard library or an allocator. By default it depends only on `memchr`, and it uses SIMD on AArch64 and x86, and on WebAssembly if you compile with `simd128`.

<!-- badges: no-alloc rfc/3986 rfc/3987 rfc/8141 whatwg/url rfc/9651 rfc/8187 rfc/2231 -->

<p>
  <a href="https://crates.io/crates/pct"><img alt="latest version on crates.io" src="https://img.shields.io/crates/v/pct?style=plastic&amp;labelColor=14284c&amp;label=crates.io&amp;color=005fb9"></a>
  <a href="https://docs.rs/pct"><img alt="documentation on docs.rs" src="https://img.shields.io/static/v1?style=plastic&amp;labelColor=14284c&amp;label=docs&amp;message=docs.rs&amp;color=005fb9"></a>
  <a href="#licence"><img alt="licence" src="https://img.shields.io/crates/l/pct?style=plastic&amp;labelColor=14284c&amp;label=licence&amp;color=1f7a37"></a>
  <a href="#stability"><img alt="oldest supported rust version" src="https://img.shields.io/crates/msrv/pct?style=plastic&amp;labelColor=14284c&amp;label=rust&amp;color=b45309"></a>
  <a href="#features"><img alt="supports no_std, no alloc" src="https://img.shields.io/static/v1?style=plastic&amp;labelColor=14284c&amp;label=supports&amp;message=no_std%2C+no+alloc&amp;color=b45309"></a>
  <br>
  <a href="https://github.com/mskvarc/pct/actions/workflows/tests.yaml?query=branch%3Amain"><img alt="tests" src="https://img.shields.io/github/actions/workflow/status/mskvarc/pct/tests.yaml?style=plastic&amp;labelColor=14284c&amp;branch=main&amp;event=push&amp;label=tests"></a>
  <a href="https://github.com/mskvarc/pct/actions/workflows/miri.yaml?query=branch%3Amain"><img alt="miri" src="https://img.shields.io/github/actions/workflow/status/mskvarc/pct/miri.yaml?style=plastic&amp;labelColor=14284c&amp;branch=main&amp;event=push&amp;label=miri"></a>
  <a href="https://www.rfc-editor.org/rfc/rfc3986"><img alt="implements rfc 3986" src="https://img.shields.io/static/v1?style=plastic&amp;labelColor=14284c&amp;label=rfc&amp;message=3986&amp;color=6f42c1"></a>
  <a href="https://www.rfc-editor.org/rfc/rfc3987"><img alt="implements rfc 3987" src="https://img.shields.io/static/v1?style=plastic&amp;labelColor=14284c&amp;label=rfc&amp;message=3987&amp;color=6f42c1"></a>
  <a href="https://www.rfc-editor.org/rfc/rfc8141"><img alt="implements rfc 8141" src="https://img.shields.io/static/v1?style=plastic&amp;labelColor=14284c&amp;label=rfc&amp;message=8141&amp;color=6f42c1"></a>
  <a href="https://url.spec.whatwg.org/"><img alt="implements whatwg url" src="https://img.shields.io/static/v1?style=plastic&amp;labelColor=14284c&amp;label=whatwg&amp;message=url&amp;color=6f42c1"></a>
  <a href="https://www.rfc-editor.org/rfc/rfc9651"><img alt="implements rfc 9651" src="https://img.shields.io/static/v1?style=plastic&amp;labelColor=14284c&amp;label=rfc&amp;message=9651&amp;color=6f42c1"></a>
  <a href="https://www.rfc-editor.org/rfc/rfc8187"><img alt="implements rfc 8187" src="https://img.shields.io/static/v1?style=plastic&amp;labelColor=14284c&amp;label=rfc&amp;message=8187&amp;color=6f42c1"></a>
  <a href="https://www.rfc-editor.org/rfc/rfc2231"><img alt="implements rfc 2231" src="https://img.shields.io/static/v1?style=plastic&amp;labelColor=14284c&amp;label=rfc&amp;message=2231&amp;color=6f42c1"></a>
</p>

**Use** &nbsp;[Getting&nbsp;started](#getting-started) · [Encode](#choose-what-is-escaped) · [Decode](#check-and-decode) · [Compare](#compare) · [Query&nbsp;strings](#read-and-write-query-strings) · [IRIs](#map-between-iris-and-uris) · [Headers](#read-and-write-header-parameters) · [No&nbsp;allocator](#work-without-an-allocator) · [Examples](#complete-examples)<br>
**Details** &nbsp;[Why&nbsp;`pct`](#why-pct) · [Where&nbsp;it&nbsp;fits](#where-it-fits) · [Standards](#standards) · [Features](#features) · [Stability](#stability) · [Correctness](#correctness) · [Benchmarks](#benchmarks)<br>
**Project** &nbsp;[Upgrading](#upgrading-from-4x) · [Community](#community) · [Licence](#licence)

## Getting started

```bash
cargo add pct
```

Each part of a URL allows different characters. Pick the set for the part you are writing, and encode with it.

```rust
use std::borrow::Cow;

use pct::{rfc3986, whatwg};

fn main() -> Result<(), pct::Error> {
    let segment = rfc3986::SEGMENT.encoder().encode("2026/12 report.pdf");
    assert_eq!(segment.to_string(), "2026%2F12%20report.pdf");

    // The same text as `encodeURIComponent` would write it.
    let value = whatwg::COMPONENT.encode("rust & simd");
    assert_eq!(value.to_string(), "rust%20%26%20simd");

    // Text that needs no escape is borrowed.
    let unchanged = rfc3986::SEGMENT.encoder().encode("report.pdf").into_cow();
    assert!(matches!(unchanged, Cow::Borrowed("report.pdf")));

    assert_eq!(&*pct::decode("caf%C3%A9")?, "café".as_bytes());
    Ok(())
}
```

The full API is on [docs.rs](https://docs.rs/pct). There are also [complete examples](#complete-examples) for tasks that need more than one call.

## Why `pct`

`pct` 5 is a complete rewrite and shares no code with [`pct-str`](https://crates.io/crates/pct-str), which 4.x was forked from. I started over because two things in 4.x didn't fit the standards. It refused a URI with bytes that aren't UTF-8, such as `r%E9sum%E9`. And `==` compared the decoded text, so `a%2Fb` was equal to `a/b`, although those are two different paths.

I also wanted the character sets of the standards in the crate, by name and tested. [`percent-encoding`](https://crates.io/crates/percent-encoding) comes with two basic sets, and its documentation asks you to build your own from them for each context.

`pct` runs in [Andromeda](https://andromeda.skvarc.com), an open-source context broker that I also write.

## Usage

### Choose what is escaped

The standards differ in four ways, and you set each of them on an `Encoder`.

- A `Set` holds the characters that stay as they are. `rfc3986::PATH` has `/` in it, for example, and `rfc3986::SEGMENT` doesn't, so a `/` inside a segment is escaped.
- `HexCase` picks `%C3`, which RFC 3986 recommends, or `%c3`, which RFC 9651 requires.
- `Percent` says what happens to a `%` that is already in the text. You can escape it, keep it if it starts an escape, or always keep it.
- `Space` writes a space as `%20`, or as `+` for a form.

You rarely have to build a set yourself. `rfc3986`, `rfc3987`, `rfc8141` and `http` have the sets of their standards, and `whatwg` has a finished encoder for each part of a URL. The one below is for a name or a value in a query, where `=`, `&` and `+` have to be escaped.

```rust
use pct::{Encoder, Percent, Set, rfc3986};

const QUERY_PART: Set = rfc3986::QUERY.remove(b'=').remove(b'&').remove(b'+');
const QUERY_PART_ENCODER: Encoder = QUERY_PART.encoder();

fn main() {
    assert_eq!(
        QUERY_PART_ENCODER.encode("a=b&c+d e/f?").to_string(),
        "a%3Db%26c%2Bd%20e/f?"
    );

    // Encode what isn't encoded yet, and leave the escapes that are there.
    let again = rfc3986::PATH.encoder().with_percent(Percent::KeepEscapes);
    assert_eq!(
        again.encode("/a%20b/c d/100%").to_string(),
        "/a%20b/c%20d/100%25"
    );
}
```

### Check and decode

A `Pct` is a string slice that is known to be valid percent-encoded text, and `PctBuf` is the owned version. `Pct::new` checks that two hex digits follow every `%`. If they don't, the error has the reason and the byte offset.

An escape can stand for any byte, so `decode()` returns bytes. Call `decode_utf8()` when you need text.

```rust
use pct::Pct;

fn main() -> Result<(), pct::Error> {
    let name = Pct::new("caf%C3%A9%FF")?;
    assert_eq!(&*name.decode(), b"caf\xC3\xA9\xFF");
    assert!(name.decode_utf8().is_err());
    assert_eq!(name.decode_utf8_lossy(), "café\u{FFFD}");

    let error = Pct::new("100%").unwrap_err();
    assert_eq!(error.to_string(), "`%` not followed by two hex digits at byte 3");
    Ok(())
}
```

If you only need to decode a string once, call `pct::decode`. It checks and decodes in one pass and stops at the first bad escape. `pct::decode_lenient` leaves bad escapes in the output, as the URL Standard specifies.

### Compare

`/%7euser`, `/%7Euser` and `/~user` are the same path in different spellings. There are three ways to compare such texts.

| Compare with | `%7E` and `~` | `%2F` and `/` |
|---|---|---|
| `==`, the text as written | different | different |
| `eq_normalized`, with the escapes in the normal form of RFC 3986 | equal | different |
| `eq_decoded`, the decoded bytes | equal | equal |

As the key of a map, a `Pct` compares like `==`. Wrap it in `NormalizedKey` or `DecodedKey` if you need one of the others.

```rust
use std::collections::HashSet;

use pct::{NormalizedKey, Pct};

fn main() -> Result<(), pct::Error> {
    let (first, second) =
        (Pct::new("/%7euser/caf%c3%a9")?, Pct::new("/~user/caf%C3%A9")?);
    assert!(first != second && first.eq_normalized(second));
    assert_eq!(first.normalize().as_str(), "/~user/caf%C3%A9");

    let paths: HashSet<NormalizedKey<&Pct>> =
        [first, second].map(NormalizedKey::new).into();
    assert_eq!(paths.len(), 1);
    Ok(())
}
```

Don't use `eq_decoded` to decide who may read a path. It treats `a%2Fb` and `a/b` as equal, but by RFC 3986 the first is one segment and the second is two.

### Read and write query strings

The `form` module reads and writes `application/x-www-form-urlencoded`, the format of HTML forms and most query strings. It follows the URL Standard.

```rust
use pct::form::{self, Serializer};

fn main() {
    let mut query = String::new();
    Serializer::new(&mut query)
        .extend_pairs([("q", "rust & simd"), ("page", "2")]);
    assert_eq!(query, "q=rust+%26+simd&page=2");

    let (name, value) = form::parse(&query).next().unwrap();
    assert_eq!(name.decode_utf8_lossy(), "q");
    assert_eq!(value.decode_utf8_lossy(), "rust & simd");
}
```

With the `serde` feature, `form::from_str` reads a query string into your own type. A `Vec` takes every value of a repeated name, and an `Option` is `None` if the name is missing. A `Cow` with `#[serde(borrow)]` borrows the text if nothing has to be decoded.

```rust
use std::borrow::Cow;

use pct::form;
use serde::Deserialize;

#[derive(Deserialize)]
struct Search<'a> {
    #[serde(borrow)]
    q: Cow<'a, str>,
    #[serde(default)]
    tag: Vec<String>,
    page: Option<u32>,
}

fn main() -> Result<(), form::DeserializeError> {
    let search: Search = form::from_str("q=simd&tag=rust+%26+c&page=2&tag=no_std")?;
    assert!(matches!(search.q, Cow::Borrowed("simd")));
    assert_eq!(search.tag, ["rust & c", "no_std"]);
    assert_eq!(search.page, Some(2));

    let error = form::from_str::<Search>("q=simd&page=two").err().unwrap();
    assert_eq!(error.name(), Some("page"));
    assert_eq!(error.to_string(), "invalid digit found in string");
    Ok(())
}
```

`from_str` uses `form::parse` internally. If you check the pairs with `form::parse` first, `from_str` sees exactly the same ones. Forms are flat, and a name such as `a[b]` doesn't create a nested value.

### Map between IRIs and URIs

An IRI is a URI that can also hold characters beyond ASCII. `rfc3987::to_uri` turns one into a URI by escaping every character beyond ASCII, so `/Dürst` becomes `/D%C3%BCrst`. `rfc3987::to_iri` goes the other way. It keeps an escape whose bytes aren't valid UTF-8. It also keeps `%2F`, because decoding it would change the meaning, and `%20`, because an IRI can't hold a space.

### Read and write header parameters

A plain `filename` in a `Content-Disposition` header can't safely hold a character such as `€`. For that there is `filename*`, whose value is encoded as RFC 8187 describes. With the `rfc8187` feature, `encode` writes that value. `prefer` takes both parameters and returns `filename*` if it decodes, or `filename` if it doesn't.

```rust
use pct::rfc8187;

fn main() {
    let value = rfc8187::encode("naïve.txt", None);
    assert_eq!(value.to_string(), "UTF-8''na%C3%AFve.txt");

    let name = rfc8187::prefer(
        Some("EURO rates.pdf"),
        Some("UTF-8''%e2%82%ac%20rates.pdf"),
    );
    assert_eq!(name.as_deref(), Some("€ rates.pdf"));
}
```

The file name comes from the sender, so remove directories and reserved names before you open a file with it.

E-mail splits long parameters into `name*0*`, `name*1*` and so on, and the `rfc2231` feature joins them. The `rfc9651` module reads and writes Display Strings, which hold Unicode text in HTTP Structured Fields.

### Work without an allocator

With default features off, you pass in the buffer. If it is too small, the error says how large it has to be.

```rust
use pct::{Pct, rfc3986};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let encoder = rfc3986::SEGMENT.encoder();
    let mut buffer = [0; 32];

    let length = encoder.encode_to_slice("naïve café", &mut buffer)?;
    assert_eq!(&buffer[..length], b"na%C3%AFve%20caf%C3%A9");

    let length = Pct::new("na%C3%AFve")?.decode_to_slice(&mut buffer)?;
    assert_eq!(&buffer[..length], "naïve".as_bytes());
    Ok(())
}
```

### Complete examples

Each of these programs answers one question and points out a mistake that is easy to make. The command `cargo run --all-features --example build_url` runs the first one.

- [Build a URL from text that a user typed](examples/build_url.rs)
- [Encode text that may already have escapes](examples/already_encoded.rs)
- [Use URLs as keys of a cache](examples/cache_key.rs)
- [Save a download under the name in its header](examples/download_name.rs)
- [Read the name of an e-mail attachment that is split into parts](examples/email_attachment.rs)
- [Replace the `percent-encoding` crate](examples/from_percent_encoding.rs)

## Where it fits

`pct` is a good fit in these cases.

- You go through a lot of URLs or query strings, for example in logs or in a crawler. At the times under [Benchmarks](#benchmarks), one core reads a billion query strings in about three and a half minutes with `pct`, and in eleven minutes with `form_urlencoded`.
- You encode for more than one place, such as a path, a form and a header, and don't want to put the character sets together yourself.
- You want an error for a bad escape. `percent-encoding` and `urlencoding` leave it in the output, as browsers do.
- You store or compare encoded text, and need to know which spellings are equal.

Something else is a better fit in these.

- Your program already depends on [`url`](https://crates.io/crates/url) and only escapes a value now and then. `percent-encoding` is in your build already, so use that. The same goes for a server with a few thousand requests a second, where you won't notice the difference in speed.
- You need to take a whole URL, URI or URN apart. `pct` works on one component at a time and doesn't handle host names. Use `url` if it has to behave like a browser, or [`iri-rs`](https://crates.io/crates/iri-rs) and [`urn-rs`](https://crates.io/crates/urn-rs), which I also write, if it has to follow the RFCs.
- You read e-mail headers with encoded-words such as `=?utf-8?Q?...?=`. That is RFC 2047, a different encoding.

## Standards

| Standard | What `pct` covers |
|---|---|
| [RFC&nbsp;3986](https://www.rfc-editor.org/rfc/rfc3986) | Sets for URIs, and the normal form of escapes |
| [RFC&nbsp;3987](https://www.rfc-editor.org/rfc/rfc3987) | Sets for IRIs, and the mapping to URIs and back |
| [RFC&nbsp;8141](https://www.rfc-editor.org/rfc/rfc8141) | Sets for URNs |
| [WHATWG&nbsp;URL](https://url.spec.whatwg.org/) | Sets that browsers use, and HTML forms |
| [RFC&nbsp;9651](https://www.rfc-editor.org/rfc/rfc9651) | Display Strings in HTTP Structured Fields |
| [RFC&nbsp;8187](https://www.rfc-editor.org/rfc/rfc8187) | HTTP header parameters such as `filename*` |
| [RFC&nbsp;2231](https://www.rfc-editor.org/rfc/rfc2231) | E-mail parameters that are split into parts |
| [RFC&nbsp;9110](https://www.rfc-editor.org/rfc/rfc9110) | The characters of an HTTP token |

Each RFC has a module named after it, such as `rfc3986`, except RFC 9110, which is in `http`. The URL Standard is in `whatwg` and `form`. RFC 8187 and RFC 2231 need the [feature](#features) with the name of their module.

Parsers differ on unusual input. The [details for each standard](docs/standards.md) show what `pct` does with it, and which section decides it.

## Features

| Feature | What it adds |
|---|---|
| `std` | Picks SSSE3 or AVX2 on x86 at run time. Turns on `alloc` |
| `alloc` | `PctBuf`, results as a `Cow`, normalising into a new string, and `form` |
| `serde` | `Serialize` and `Deserialize` for `Pct` and `PctBuf`. With `alloc`, also `form::from_str` |
| `rfc8187` | Extended header parameters, with language tags read by `endonym` |
| `rfc2231` | MIME parameters that are split into sections. Turns on `rfc8187` |
| `encoding_rs` | Charsets other than UTF-8, for URLs, forms and header parameters |

`std` is on by default. With default features off, `pct` needs neither `std` nor an allocator. With `serde`, a `Pct` or `PctBuf` is checked when it is read.

## Stability

`pct` follows [Semantic Versioning](https://semver.org). It needs Rust 1.89.0 or later, and I only raise that in a minor release.

The sets from the RFCs don't change. The encoders in `whatwg` follow a living standard, so they can change in a minor release, and the changelog says so when they do.

## Correctness

`pct` is tested with hundreds of conformance cases from browsers, other languages and the RFCs, and with more than 600,000 real URLs and forms. The [list of test sources](tests/corpus/sources.md) says where they come from.

- Property tests and fuzzing compare the fast code with a slow implementation that follows the specifications as directly as possible.
- Every SIMD version is tested against the scalar code.
- The tests run on Linux, macOS and Windows, and on x86-64, AArch64, i686, big-endian s390x and WebAssembly.
- `unsafe` is denied by default. It is allowed in the vector code, for output to memory that isn't initialised yet, for casts between `str` and `Pct`, and for text that is known to be UTF-8. Miri runs the portable code and the SSE2, SSSE3 and AVX2 code.
- No input makes a function panic.

## Benchmarks

I measured the average time per item on real URLs, on an Intel Core i9-9980HK at 2.4&nbsp;GHz. Lower is better.

<!-- table: short Encode encode_cow:part encode_cow:url -->

| Encode | A URL part | A whole URL |
|---|--:|--:|
| **`pct`** | **22&nbsp;ns** | **100&nbsp;ns** |
| `percent-encoding` 2.3.2 | 56&nbsp;ns | 525&nbsp;ns |
| `urlencoding` 2.1.3 | 86&nbsp;ns | 485&nbsp;ns |

<!-- /table -->

<!-- table: short Decode decode_lenient:part decode_lenient:escaped -->

| Decode | A URL part | A part with escapes |
|---|--:|--:|
| **`pct`** | **15&nbsp;ns** | **75&nbsp;ns** |
| `urlencoding` 2.1.3 | 36&nbsp;ns | 183&nbsp;ns |
| `percent-encoding` 2.3.2 | 44&nbsp;ns | 393&nbsp;ns |

<!-- /table -->

<!-- table: short Query_string form_parse:query:Read form_write:query:Write -->

| Query string | Read | Write |
|---|--:|--:|
| **`pct`** | **202&nbsp;ns** | **127&nbsp;ns** |
| `form_urlencoded` 1.2.3 | 646&nbsp;ns | 471&nbsp;ns |

<!-- /table -->

It takes `pct` 428&nbsp;ns to read a query string into a `HashMap`, and `serde_urlencoded` 0.7.1 takes 890&nbsp;ns.

A URL part is a path segment, or a name or value from the query string. On an Apple M3 Max, `pct` is about 2 to 6 times as fast as these crates.

With very short texts, `percent-encoding` and `urlencoding` can be faster than `pct`. `urlencoding` is also faster at decoding short non-ASCII text to UTF-8, and takes half the time. All of these crates are quick, and even the slowest one here encodes a thousand URLs in less than a millisecond. The difference matters if you process a lot of text.

The [full benchmark results](docs/benchmarks.md) cover both CPUs, more libraries and the cases where others are faster. They also show how to run a smaller benchmark yourself. The program behind these tables isn't published yet.

### What makes it fast

More than half of the URL parts in this benchmark have 8 bytes or fewer, and about 95% of all parts need no change. `pct` is built for that kind of text first.

- If a short text needs no change, `pct` finds that out in a few steps. A `Cow` result then borrows your text, so nothing is copied or allocated.
- SIMD instructions test 16 or 32 bytes at once. A set is a table with one bit for each ASCII character, and all of these bytes are looked up in it together. Your own sets use the same code as the built-in ones.
- Every escape moves the text after it. `pct` looks up in a table how several bytes have to move, and moves them together. A simple loop needs an `if` for each byte instead, and the CPU loses time whenever it guesses one wrong.
- With `std`, `pct` checks once what an x86 CPU can do, and then uses AVX2, SSSE3 or SSE2. SSE2 can't do these lookups. There `pct` works with comparisons and handles most escapes one by one, which is slower, as the [times for older CPUs](docs/benchmarks.md#older-x86-cpus) show.

I kept each of these because it was faster when I measured it. The [design of the SIMD code](docs/simd.md) describes them in more detail, and also what didn't work.

## Upgrading from 4.x

Version 5 is a new design, so version 4 code doesn't compile unchanged. `PctStr` is now `Pct`, and `PctString` is now `PctBuf`. After you rename them, two things compile again but behave differently.

- `==`, ordering and hashing now compare the encoded text. Version 4 compared the decoded text, and `eq_decoded` and `DecodedKey` still do.
- `len()` now returns the length of the encoded text in bytes. Version 4 returned the number of decoded characters.

The [notes on version 5.0.0](CHANGELOG.md#500---2026-12-23) list the replacement for every other item.

## Community

- Ask questions in [discussions](https://github.com/mskvarc/pct/discussions).
- Report bugs and suggest features in [issues](https://github.com/mskvarc/pct/issues). If something is slower than it should be, that belongs there too.
- [Contributing](CONTRIBUTING.md) covers the setup and the checks that a pull request has to pass.
- Please report security problems privately, as the [security policy](SECURITY.md) explains.

Everyone here follows the [Code of Conduct](CODE_OF_CONDUCT.md).

## Licence

Licensed under either of the [Apache License, Version 2.0](LICENSE-APACHE.md) or the [MIT licence](LICENSE-MIT.md), at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
