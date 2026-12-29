# How `pct` follows its standards

This page shows what `pct` does with unusual input, and which part of a standard it follows there. It is for people who need the same result as another program, or who wonder why a text was refused. The [overview](../README.md#standards) lists what `pct` covers of each standard.

**Standards** · [URIs](#uris) · [IRIs](#iris) · [URNs](#urns) · [URLs and forms](#urls-and-forms) · [Display Strings](#display-strings) · [Header parameters](#header-parameters) · [E-mail parameters](#e-mail-parameters)\
**Compare** · [Where other parsers differ](#where-other-parsers-differ)

## URIs

[RFC 3986](https://www.rfc-editor.org/rfc/rfc3986) defines what an escape is, and which characters each part of a URI can hold.

| Input | Result |
|---|---|
| `100%` | Refused by `Pct::new`, because two hex digits have to follow every `%` ([§&nbsp;2.1](https://www.rfc-editor.org/rfc/rfc3986#section-2.1)) |
| `%FF` | Accepted, because an escape can stand for any byte ([§&nbsp;2.1](https://www.rfc-editor.org/rfc/rfc3986#section-2.1)) |
| `%7e` | Normalised to `~`, which never needs an escape ([§&nbsp;2.3](https://www.rfc-editor.org/rfc/rfc3986#section-2.3)) |
| `%2f` | Normalised to `%2F` ([§&nbsp;2.1](https://www.rfc-editor.org/rfc/rfc3986#section-2.1)), which is not the same as `/` ([§&nbsp;2.2](https://www.rfc-editor.org/rfc/rfc3986#section-2.2)) |
| `/%2e%2e/a` | Normalised to `/../a` ([§&nbsp;2.3](https://www.rfc-editor.org/rfc/rfc3986#section-2.3)). Removing the `..` as well ([§&nbsp;6.2.2.3](https://www.rfc-editor.org/rfc/rfc3986#section-6.2.2.3)) is left to you |

- `Pct::new` checks the escapes and nothing else, so `a b` passes. `Pct::new_in` also checks that every other character is in the set you pass.
- An `Encoder` made from a set escapes every `%`. A space that is encoded twice becomes `%2520`, and RFC 3986 [forbids that](https://www.rfc-editor.org/rfc/rfc3986#section-2.4). If a text may already have escapes, `Percent::KeepEscapes` keeps them. Don't use it for raw text, because a `%20` in there would then be read as a space.
- `Pct::normalize` changes only the escapes. Lower case for the scheme and the host, and the removal of `.` and `..`, are left to a URI parser. `rfc3986::dot_segment` recognises both of these segments, even when they are escaped.

## IRIs

[RFC 3987](https://www.rfc-editor.org/rfc/rfc3987) adds characters beyond ASCII. It also says how to turn an IRI into a URI and back, which `to_uri` and `to_iri` do.

| Input | Result |
|---|---|
| `é` | `to_uri` writes `%C3%A9` ([§&nbsp;3.1](https://www.rfc-editor.org/rfc/rfc3987#section-3.1)) |
| A space | `to_uri` keeps it, although the RFC says to escape it or to fail ([§&nbsp;3.1](https://www.rfc-editor.org/rfc/rfc3987#section-3.1)) |
| `%7E` | `to_iri` writes `~` ([§&nbsp;3.2](https://www.rfc-editor.org/rfc/rfc3987#section-3.2)) |
| `%2F`, `%20` | `to_iri` keeps them ([§&nbsp;3.2](https://www.rfc-editor.org/rfc/rfc3987#section-3.2)) |
| `%E9` | `to_iri` keeps it, because it isn't UTF-8 ([§&nbsp;3.2](https://www.rfc-editor.org/rfc/rfc3987#section-3.2)) |
| `%E2%80%8E` | `to_iri` keeps it, because an IRI can't hold U+200E ([§&nbsp;4.1](https://www.rfc-editor.org/rfc/rfc3987#section-4.1)) |
| `%EE%80%80` | `to_iri` keeps it, and `to_iri_query` writes U+E000 ([§&nbsp;2.2](https://www.rfc-editor.org/rfc/rfc3987#section-2.2)) |

- `to_uri` doesn't check its input. An IRI can't hold a space or any of `` <>"{}|\^` ``, but `to_uri` leaves them in the output. If the text comes from outside, check each component with `Pct::new_in` first.
- `to_uri` escapes a host name like the rest, so `http://é.example` becomes `http://%C3%A9.example`. The RFC also allows Punycode there, but `pct` doesn't know which part of the text is the host.
- `é` can be one character, or an `e` with a combining accent. The RFC says not to convert one into the other in text that is already Unicode, so `to_uri` keeps what it gets.
- The grammar allows U+200E, U+200F and U+202A to U+202E, which set the direction of writing, but section 4.1 forbids them. The sets in `rfc3987` leave them out, and `to_iri` keeps their escapes.
- `to_iri` decodes every other character beyond ASCII that an IRI can hold outside its query. Private-use characters such as U+E000 are allowed only in the query, so only `to_iri_query` decodes them.
- Some characters look like others, such as a full-width `Ａ`. [Section 6.1](https://www.rfc-editor.org/rfc/rfc3987#section-6.1) says that they should be avoided, but section 3.2 lets each program decide. `to_iri` decodes them.

## URNs

[RFC 8141](https://www.rfc-editor.org/rfc/rfc8141) takes its characters from RFC 3986, but it compares names in another way.

- `urn:example:a%7Eb` and `urn:example:a~b` are two different URNs, because [section 3.1](https://www.rfc-editor.org/rfc/rfc8141#section-3.1) forbids decoding when you compare. The case of the hex digits makes no difference, so `%7E` and `%7e` are the same.
- For the escapes of a URN, normalise with `rfc8141::NORMALIZER`. `Pct::normalize` follows RFC 3986 and would turn the first URN above into the second.
- The same section also ignores the case of `urn:example:`, and everything from `?+`, `?=` or `#` on. `NORMALIZER` doesn't, so leave that to a URN parser such as [`urn-rs`](https://crates.io/crates/urn-rs).
- A set lists characters and knows nothing about their order. By [section 2](https://www.rfc-editor.org/rfc/rfc8141#section-2), the name after `urn:example:` can't be empty or start with `/`, but `Pct::new_in` accepts both. `encode_nss` escapes every `/`, and it leaves an empty text empty.

## URLs and forms

The [URL Standard](https://url.spec.whatwg.org/) describes what browsers do, and it keeps changing. `pct` follows the [version of 8 December 2026](https://url.spec.whatwg.org/commit-snapshots/a08ef586d5425254f5555838ab91ef80445b5843/).

| Input | Result |
|---|---|
| `100%` | `decode_lenient` keeps the `%` ([§&nbsp;1.3](https://url.spec.whatwg.org/#percent-encoded-bytes)) |
| `[a]` | `whatwg::PATH` keeps the brackets ([§&nbsp;1.3](https://url.spec.whatwg.org/#percent-encoded-bytes)) |
| `a=1;b=2` | One pair, because only `&` separates pairs ([§&nbsp;5.1](https://url.spec.whatwg.org/#urlencoded-parsing)) |
| `a=1&&b=2` | Two pairs ([§&nbsp;5.1](https://url.spec.whatwg.org/#urlencoded-parsing)) |
| `a=b=c` | The name `a` with the value `b=c` ([§&nbsp;5.1](https://url.spec.whatwg.org/#urlencoded-parsing)) |
| `a=%FF` | U+FFFD from `decode_utf8_lossy` ([§&nbsp;5.1](https://url.spec.whatwg.org/#urlencoded-parsing)) |

- The output of the `whatwg` encoders isn't always a valid URI. RFC 3986 doesn't allow brackets in a path, for example, so `rfc3986::PATH` escapes them.
- `PATH`, `QUERY`, `FRAGMENT` and the other encoders of the URL parser keep a `%` as it is, because the standard does. `COMPONENT` and `FORM` are for single values, and they escape it.
- `form::parse` takes a query without its `?`. JavaScript's `URLSearchParams` removes one at the start, and `form::parse` reads it as part of the first name.
- The standard replaces bytes that aren't UTF-8 with U+FFFD. If you want an error instead, call `decode_utf8` on the name or value.

## Display Strings

[Section 4.2.10 of RFC 9651](https://www.rfc-editor.org/rfc/rfc9651#section-4.2.10) gives the steps for reading a Display String, and `pct` follows them exactly.

| Input | Result |
|---|---|
| `%"%C3%BC"` | Refused, because the hex digits have to be lower case |
| `%"%ff"` | Refused, because it isn't UTF-8 |
| `%"ü"` | Refused, because `ü` has to be escaped |
| `%"%61"` | Read as `a`, although the escape isn't needed |
| `%"a";b=1` | Read as `a`, and `;b=1` is returned as the rest |

## Header parameters

[RFC 8187](https://www.rfc-editor.org/rfc/rfc8187) is about values such as `UTF-8''na%C3%AFve.txt`, which the `rfc8187` feature reads and writes. They have a charset, an optional language and the escaped text.

| Input | Result |
|---|---|
| `UTF-8''a%FF` | An error from `decode`, and `a` with U+FFFD from `decode_lossy` ([§&nbsp;3.2.1](https://www.rfc-editor.org/rfc/rfc8187#section-3.2.1)) |
| `iso-8859-1''%80` | U+0080, because this charset isn't windows-1252 |
| `''a` | Refused, because the charset is missing ([§&nbsp;3.2.1](https://www.rfc-editor.org/rfc/rfc8187#section-3.2.1)) |
| `UTF-8'en_US'a` | Refused, because `en_US` isn't a language tag ([§&nbsp;3.2.1](https://www.rfc-editor.org/rfc/rfc8187#section-3.2.1)) |
| `"UTF-8''a"` | Refused, because of the quotes ([§&nbsp;3.2.2](https://www.rfc-editor.org/rfc/rfc8187#section-3.2.2)) |

- `ParseOptions` can allow the last three, each on its own. A `%` without two hex digits is always refused.
- The RFC lets you ignore a value with bytes that can't be decoded, remove these bytes or replace them. `decode` returns an error, so you can ignore the value, and `decode_lossy` replaces them.
- `pct` writes only UTF-8, as the RFC requires. It also reads US-ASCII and ISO-8859-1, and the RFC encourages the second one for compatibility with old code. With the `encoding_rs` feature, `decode_any_charset` reads more.
- If a header has both `filename` and `filename*`, `prefer` takes the second one when it can be decoded. That is what [section 4.2](https://www.rfc-editor.org/rfc/rfc8187#section-4.2) suggests.
- Uploads with `multipart/form-data` [must not use](https://www.rfc-editor.org/rfc/rfc7578#section-4.2) `filename*`. `whatwg::MULTIPART_NAME` encodes a file name for them as the HTML Standard says.
- A `Set` can't hold a `%`, so `http::TCHAR` doesn't have it, although it can be in a [token](https://www.rfc-editor.org/rfc/rfc9110#section-5.6.2). `http::is_token` accepts it.

## E-mail parameters

[RFC 2231](https://www.rfc-editor.org/rfc/rfc2231) splits a long value into numbered parameters such as `f*0` and `f*1`, which the `rfc2231` feature reads and writes. The RFC doesn't say what to do when these parts don't fit together. Where the table links no section of it, `pct` made the choice.

| Input | Result |
|---|---|
| `f*1=b`<br>`f*0=a` | `ab`, in any order ([§&nbsp;3](https://www.rfc-editor.org/rfc/rfc2231#section-3)) |
| `f*0=a`<br>`f*2=c` | `a`, because the value ends at the gap |
| `f*0=a`<br>`f*0=b` | An error, because a part is there twice |
| `f*=UTF-8''b`<br>`f*0=a` | An error, because there are two values |
| `f*0=a`<br>`f*01=b` | `a`, because `01` has a leading zero, so `f*01` is ignored ([§&nbsp;3](https://www.rfc-editor.org/rfc/rfc2231#section-3)) |
| `f*0*=UTF-8''%C3`<br>`f*1*=%A9` | `é`, because the bytes of all parts are joined before they are read as UTF-8 |
| `f*=''a` | An error from `decode`, because no charset is named ([§&nbsp;4](https://www.rfc-editor.org/rfc/rfc2231#section-4)) |
| `boundary*=UTF-8''b` | Ignored ([erratum&nbsp;3269](https://www.rfc-editor.org/errata/eid3269)) |

- An error in one value doesn't affect the others, so you can still use the plain `filename` if there is one.
- A value that starts with `''` names no charset, so you pick one with `decode_as`. The RFC doesn't allow a default there. If the name of the first part doesn't end in `*`, `decode` reads the value as UTF-8.
- Erratum 3269 says that this way of writing must not change `boundary` and `charset`. `pct` ignores both when their names have a `*`, because otherwise two programs could split the same message in different places. The erratum is held for a later version of the RFC.
- The rule for the numbers in section 7 has one bracket too many. [Erratum 7326](https://www.rfc-editor.org/errata/eid7326) removes it and confirms that the numbers have no leading zeros.
- By default, a value can have 64 parts, and a header 1,000 parameters with a `*` in their names. `Limits` changes both.
- Values in HTTP headers [aren't split](https://www.rfc-editor.org/rfc/rfc8187#section-3.1), so an HTTP parser doesn't need the `rfc2231` module.

## Where other parsers differ

| Input | Results |
|---|---|
| `100%` | `decode` returns an error, and `decode_lenient` keeps the `%`. [`percent-encoding`](https://crates.io/crates/percent-encoding) 2.3.2, [`urlencoding`](https://crates.io/crates/urlencoding) 2.1.3 and Python 3.15.3 keep it too |
| `a=1;b=2` | `pct` reads one pair. Go 1.27.5 refuses the `;` |
| `a=1&&b=2` | `pct` reads two pairs. Ruby 4.0.10 reads an empty one between them |
| `a=%zz` | `pct` reads the value `%zz`. Go 1.27.5 refuses it |
| `iso-8859-1''%80` | `pct` reads U+0080. The [Encoding Standard](https://encoding.spec.whatwg.org/#names-and-labels) treats the label `iso-8859-1` as windows-1252, where this is `€` |
| `UTF-8''a b` | `pct` returns an error. Python 3.15.3 reads `a b` with its `compat32` policy, and `a` with `default` |
| `boundary*=UTF-8''b` | `pct` ignores it. Python 3.15.3 and Go 1.27.5 read it as the `boundary`, and Go's development version ignores it |
