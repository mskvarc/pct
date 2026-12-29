# Benchmarks

These are the times that `pct` and other libraries take to encode, decode and check percent-encoded text. They are nanoseconds per item, and lower is better. The lowest time in each column is bold, together with every time within 5% of it.

**Results** · [Encode](#encode) · [Decode](#decode) · [Check](#check) · [Query strings](#query-strings) · [Text that I never tuned for](#text-that-i-never-tuned-for) · [Where other libraries are faster](#where-other-libraries-are-faster) · [Older x86 CPUs](#older-x86-cpus)\
**Method** · [Inputs](#inputs) · [Computers](#computers) · [How I measured](#how-i-measured) · [Libraries](#libraries) · [Run it yourself](#run-it-yourself)

## In short

With the URLs of popular websites, `pct` has the lowest time in every table, on both computers. Other libraries are faster with some texts of one to eight bytes and with short text beyond ASCII. [These cases](#where-other-libraries-are-faster) have their own section.

All of these libraries are quick. The slowest one here encodes a thousand URLs in less than a millisecond, so the difference matters only if you process a lot of text.

## Inputs

| Input | What it is |
|---|---|
| Part<br>18&nbsp;bytes | A path segment, or a name or value from the query string |
| Escaped<br>71&nbsp;bytes | The parts that contain a `%` |
| URL<br>87&nbsp;bytes | The complete URL |
| Query<br>98&nbsp;bytes | Everything between `?` and `#` |
| Article<br>18&nbsp;bytes | A path segment of a Russian or Arabic Wikipedia address, without escapes |

The lengths are averages. All but the articles come from [100,000 URLs of popular websites](https://github.com/ada-url/url-various-datasets/tree/main/top100), collected by the authors of the Ada URL parser.

## Computers

The tables show an Intel Core i9-9980HK. It does nothing but benchmarks, and its clock is fixed at 2.4&nbsp;GHz. That keeps the times steady, but they are longer than in normal use.

Below each table you can open the same one for an Apple M3 Max. Compare the libraries with each other and not the two CPUs.

## Encode

Every library here escapes all characters except the `unreserved` ones of RFC 3986.

### Borrow the text if nothing changes

`encoder().encode(text).into_cow()`

<!-- table: times encode_cow part url -->

| Library | Part | URL |
|---|--:|--:|
| **`pct`** | **22** | **100** |
| `percent-encoding` | 56 | 525 |
| `urlencoding` | 86 | 485 |

<details>
<summary>On the Apple M3 Max</summary>

| Library | Part | URL |
|---|--:|--:|
| **`pct`** | **4.2** | **45** |
| `percent-encoding` | 16 | 254 |
| `urlencoding` | 27 | 165 |

</details>

<!-- /table -->

### Return a new `String`

`encoder().encode(text).to_string()`

<!-- table: times encode_string part url -->

| Library | Part | URL |
|---|--:|--:|
| **`pct`** | **39** | **101** |
| curl (C) | 57 | 197 |
| `percent-encoding` | 69 | 513 |
| `fluent-uri` | 93 | 594 |
| `urlencoding` | 101 | 485 |
| Boost.URL (C++) | 108 | 371 |

<details>
<summary>On the Apple M3 Max</summary>

| Library | Part | URL |
|---|--:|--:|
| **`pct`** | **20** | **46** |
| Boost.URL (C++) | 30 | 115 |
| curl (C) | 32 | 98 |
| `percent-encoding` | 36 | 238 |
| `urlencoding` | 44 | 173 |
| `fluent-uri` | 46 | 269 |

</details>

<!-- /table -->

### Append to a `String`

`encoder().encode_into(text, &mut out)`

<!-- table: times encode_into part url -->

| Library | Part | URL |
|---|--:|--:|
| **`pct`** | **21** | **79** |
| `percent-encoding` | 62 | 345 |
| `urlencoding` | 94 | 454 |
| Boost.URL (C++) | 99 | 356 |

<details>
<summary>On the Apple M3 Max</summary>

| Library | Part | URL |
|---|--:|--:|
| **`pct`** | **4.5** | **21** |
| `percent-encoding` | 14 | 114 |
| `urlencoding` | 14 | 125 |
| Boost.URL (C++) | 19 | 99 |

</details>

<!-- /table -->

### Write into a byte slice

`encoder().encode_to_slice(text, &mut buffer)`

<!-- table: times encode_slice part url -->

| Library | Part | URL |
|---|--:|--:|
| **`pct`** | **21** | **76** |
| URI-Encode-C (C) | 38 | 155 |
| Boost.URL (C++) | 47 | 213 |
| uriparser (C) | 51 | 275 |
| `parse-net` | 107 | 565 |

<details>
<summary>On the Apple M3 Max</summary>

| Library | Part | URL |
|---|--:|--:|
| **`pct`** | **4.0** | **21** |
| URI-Encode-C (C) | 9.3 | 50 |
| Boost.URL (C++) | 9.7 | 58 |
| uriparser (C) | 17 | 114 |
| `parse-net` | 22 | 147 |

</details>

<!-- /table -->

## Decode

These calls keep a `%` that isn't followed by two hex digits, as most libraries do.

### To bytes

`decode_lenient(text).into_bytes()` borrows the text if there is nothing to decode.

<!-- table: times decode_lenient part escaped -->

| Library | Part | Escaped |
|---|--:|--:|
| **`pct`** | **15** | **75** |
| `urlencoding` | 36 | 183 |
| `urldecoder` | 44 | 240 |
| `percent-encoding` | 44 | 393 |

<details>
<summary>On the Apple M3 Max</summary>

| Library | Part | Escaped |
|---|--:|--:|
| **`pct`** | **3.4** | **31** |
| `urlencoding` | 9.4 | 70 |
| `urldecoder` | 11 | 103 |
| `percent-encoding` | 12 | 137 |

</details>

<!-- /table -->

### To UTF-8 text

`decode_lenient(text).into_utf8()`

<!-- table: times decode_utf8 part escaped -->

| Library | Part | Escaped |
|---|--:|--:|
| **`pct`** | **31** | **116** |
| `urlencoding` | 41 | 219 |
| `percent-encoding` | 80 | 435 |

<details>
<summary>On the Apple M3 Max</summary>

| Library | Part | Escaped |
|---|--:|--:|
| **`pct`** | **5.5** | **43** |
| `urlencoding` | 9.7 | 81 |
| `percent-encoding` | 17 | 145 |

</details>

<!-- /table -->

`urlencoding` is faster with the articles, which have letters beyond ASCII and nothing to decode. It takes half the time on the i9, and 10% less on the M3 Max.

<!-- table: times decode_utf8 article -->

| Library | Article |
|---|--:|
| `urlencoding` | **28** |
| **`pct`** | 58 |
| `percent-encoding` | 84 |

<details>
<summary>On the Apple M3 Max</summary>

| Library | Article |
|---|--:|
| `urlencoding` | **8.6** |
| **`pct`** | 9.6 |
| `percent-encoding` | 18 |

</details>

<!-- /table -->

## Check

`Pct::new(text)` checks that two hex digits follow every `%`.

<!-- table: times validate part escaped -->

| Library | Part | Escaped |
|---|--:|--:|
| **`pct`** | **13** | **32** |
| `parse-net` | 30 | 127 |
| Boost.URL (C++) | 37 | 136 |

<details>
<summary>On the Apple M3 Max</summary>

| Library | Part | Escaped |
|---|--:|--:|
| **`pct`** | **2.3** | **8.2** |
| `parse-net` | 7.3 | 30 |
| Boost.URL (C++) | 8.0 | 27 |

</details>

<!-- /table -->

## Query strings

### Read the names and values

`form::parse(text)`

<!-- table: times form_parse query -->

| Library | Query |
|---|--:|
| **`pct`** | **202** |
| `sorug` | 552 |
| `form_urlencoded` | 646 |

<details>
<summary>On the Apple M3 Max</summary>

| Library | Query |
|---|--:|
| **`pct`** | **61** |
| `sorug` | 200 |
| `form_urlencoded` | 275 |

</details>

<!-- /table -->

### Read into a `HashMap<String, String>`

`form::from_str(text)`, with the `serde` feature

<!-- table: times form_read_map query -->

| Library | Query |
|---|--:|
| **`pct`** | **428** |
| `serde_urlencoded` | 890 |
| `serde-querystring` | 899 |
| `serde_html_form` | 1,037 |
| `serde_qs` | 1,062 |

<details>
<summary>On the Apple M3 Max</summary>

| Library | Query |
|---|--:|
| **`pct`** | **204** |
| `serde_urlencoded` | 382 |
| `serde-querystring` | 405 |
| `serde_qs` | 430 |
| `serde_html_form` | 457 |

</details>

<!-- /table -->

### Write

`form::Serializer`

<!-- table: times form_write query -->

| Library | Query |
|---|--:|
| **`pct`** | **127** |
| `form_urlencoded` | 471 |

<details>
<summary>On the Apple M3 Max</summary>

| Library | Query |
|---|--:|
| **`pct`** | **31** |
| `form_urlencoded` | 156 |

</details>

<!-- /table -->

## Text that I never tuned for

I used the popular websites while I worked on the speed of `pct`, so they could favour it. These are the times for the parts and query strings of 40,000 URLs from Common Crawl, which I kept apart until the end. The last column has the fastest other library.

<!-- table: next crawl -->

|  | `pct` | Fastest other |
|---|--:|:--|
| Encode a part, borrowed | **20** | 46<br>`percent-encoding` |
| Encode a part into a new `String` | **37** | 53<br>curl (C) |
| Decode a part to bytes | **12** | 32<br>`urlencoding` |
| Decode a part to UTF-8 | **28** | 38<br>`urlencoding` |
| Check a part | **10** | 27<br>`parse-net` |
| Read a query string | **150** | 396<br>`sorug` |
| Write a query string | **101** | 255<br>`form_urlencoded` |

<details>
<summary>On the Apple M3 Max</summary>

|  | `pct` | Fastest other |
|---|--:|:--|
| Encode a part, borrowed | **3.9** | 13<br>`percent-encoding` |
| Encode a part into a new `String` | **20** | 26<br>Boost.URL (C++) |
| Decode a part to bytes | **3.0** | 7.3<br>`urlencoding` |
| Decode a part to UTF-8 | **4.5** | 7.9<br>`urlencoding` |
| Check a part | **2.0** | 5.8<br>`parse-net` |
| Read a query string | **48** | 132<br>`sorug` |
| Write a query string | **22** | 84<br>`form_urlencoded` |

</details>

<!-- /table -->

## Where other libraries are faster

I timed 707 pairs of an operation and an input, and made many of them up to find weak spots. Another library was more than 5% faster in 34 of them on the i9 and in 17 on the M3 Max. Most of these are texts of one to eight bytes. These are the main cases for each CPU.

<!-- table: lost faster -->

|  | `pct` | Fastest other |
|---|--:|:--|
| Encode 1 byte, borrowed | 6.3 | **5.4**<br>`percent-encoding` |
| Encode 1 byte into a slice | 10 | **3.9**<br>URI-Encode-C (C) |
| Encode 24 bytes into a slice, all escaped | 29 | **21**<br>URI-Encode-C (C) |
| Decode 1 byte | 4.2 | **3.7**<br>`urlencoding` |
| Decode an article to UTF-8 | 58 | **28**<br>`urlencoding` |
| Decode 128 bytes without escapes, appended | 20 | **16**<br>`urldecoder` |
| Check 1 byte | 4.6 | **3.5**<br>`parse-net` |
| Check 4 bytes as a query | 9.6 | **7.1**<br>`fluent-uri` |

<details>
<summary>On the Apple M3 Max</summary>

|  | `pct` | Fastest other |
|---|--:|:--|
| Encode 1 byte, borrowed | 1.6 | **1.1**<br>`percent-encoding` |
| Encode 1 byte into a slice | 2.2 | **1.6**<br>URI-Encode-C (C) |
| Encode 8 bytes into a new `String` | 13 | **12**<br>Boost.URL (C++) |
| Decode 1 byte | 1.1 | **0.8**<br>`urlencoding` |
| Decode an article to UTF-8 | 9.6 | **8.6**<br>`urlencoding` |
| Decode 128 bytes without escapes, appended | 6.2 | **4.8**<br>`urldecoder` |
| Check 1 byte | 1.2 | **1.1**<br>`parse-net` |

</details>

<!-- /table -->

## Older x86 CPUs

`pct` picks the instructions when your program runs. These are the times on the i9 with `pct` limited to older ones. [What makes it fast](../README.md#what-makes-it-fast) explains the difference.

<!-- table: own levels -->

|  | AVX2 | SSSE3 | SSE2 |
|---|--:|--:|--:|
| Encode a part | 22 | 25 | 33 |
| Encode a URL | 100 | 129 | 286 |
| Decode a part | 15 | 15 | 17 |
| Decode an escaped part | 75 | 78 | 110 |

<!-- /table -->

## How I measured

- Every library does the same work. I compared all results, and left out a text for everyone if one library rejects it or answers differently.
- For each library I timed the fastest public call that does the job.
- Everything is built with Rust 1.101.0 in release mode, with fat LTO and one codegen unit, and without flags for a specific CPU. The C and C++ libraries are built with `-O3`, and on Intel also with `-march=x86-64-v3`.
- The times of the C and C++ libraries include the call from Rust, which takes 2.5&nbsp;ns on the i9 and 0.8&nbsp;ns on the M3 Max.
- A time is the median of five runs on the i9 and six on the M3 Max. Each run goes through up to 4,096 different texts, so the CPU can't learn a single one.
- On the i9, every run has the functions of the program in another order. The order alone can change a time, and the median evens that out. The M3 Max runs all have the same order.
- Two builds of the same code differ by less than 5% in most cases, so I treat smaller differences as a tie.
- StringZilla also uses SIMD for this work. I haven't timed it.

## Libraries

I measured `pct` 5.1.1 on 29 December 2026 against these versions.

| Library | What it is |
|---|---|
| [`percent-encoding`](https://crates.io/crates/percent-encoding) 2.3.2 | Percent-encoding, from the project of `url` |
| [`form_urlencoded`](https://crates.io/crates/form_urlencoded) 1.2.3 | Forms, from the project of `url` |
| [`urlencoding`](https://crates.io/crates/urlencoding) 2.1.3 | Percent-encoding |
| [`urldecoder`](https://crates.io/crates/urldecoder) 3.0.0 | Decoding of URLs in batches |
| [`serde_urlencoded`](https://crates.io/crates/serde_urlencoded) 0.7.1 | Forms with Serde |
| [`serde_html_form`](https://crates.io/crates/serde_html_form) 0.4.2 | Forms with Serde |
| [`serde_qs`](https://crates.io/crates/serde_qs) 1.1.3 | Query strings with Serde |
| [`serde-querystring`](https://crates.io/crates/serde-querystring) 0.3.0 | Query strings with Serde |
| [`fluent-uri`](https://crates.io/crates/fluent-uri) 0.4.1 | A library for URIs and IRIs |
| [`parse-net`](https://crates.io/crates/parse-net) 0.10.0 | Parsers for Internet message fields |
| [`sorug`](https://crates.io/crates/sorug) 0.6.7 | A URL parser by the WHATWG standard |
| [Boost.URL](https://github.com/boostorg/url) 1.93.0 | A URL library for C++ |
| [curl](https://curl.se/libcurl/) 8.24.0 | A library for network transfers in C |
| [uriparser](https://uriparser.github.io/) 1.0.3 | A URI parser in C |
| URI-Encode-C | Percent-encoding in C |

## Run it yourself

```sh
tests/corpus/fetch-urls.sh
cargo bench --all-features \
  --bench speed -- top100
```

This compares `pct` with the Rust crates except `sorug` and `urldecoder`. The first command downloads the URL lists, about 26&nbsp;MB. Criterion shows the time for a whole list and not for one item, so compare the rows with each other.

The tables come from a larger program that also has the C and C++ libraries. It isn't published yet.
