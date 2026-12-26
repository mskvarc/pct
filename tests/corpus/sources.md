# External test corpus: sources

Every file in this directory was downloaded unchanged from a pinned upstream commit, except the verbatim extracts `cpython/rfc2231_tests.py`, `cpython/parse_qsl_tests.py`, `go/parse_query_tests.go` and `ruby/decode_www_form_tests.rb`, and the JSON files converted from upstream cases, all described below. The files are test data only and are never executed. Each upstream licence applies to the files taken from that repository, and `licenses/` holds a copy of each, taken from the same commit: `structured-field-tests.md`, `wpt.md`, `go.txt`, `content-disposition.txt`, `cpython.txt`, `node.txt` and `ruby.txt`. The URL lists and the forms are not in the repository, and their licences are upstream.

## httpwg/structured-field-tests

Repository: https://github.com/httpwg/structured-field-tests at commit d2631437ac370a3a231be9f1d71aa8bfbf91a007. Licence: BSD-3-Clause (IETF Trust variant, see LICENSE.md upstream).

`sf/display-string.json` is upstream `display-string.json`. It is the only root-level test file that mentions "display".

`sf/examples.json` is upstream `examples.json`.

## web-platform-tests/wpt

Repository: https://github.com/web-platform-tests/wpt at commit c08073a4371653cd3bb9cba75c6ccbd5dbfc5f17. Licence: BSD-3-Clause (see LICENSE.md upstream).

`wpt/percent-encoding.json` is upstream `url/resources/percent-encoding.json`.

`wpt/urltestdata.json` is upstream `url/resources/urltestdata.json`.

`wpt/setters_tests.json` is upstream `url/resources/setters_tests.json`.

`wpt/urlencoded-parser.any.js` is upstream `url/urlencoded-parser.any.js`. It is JavaScript kept as data. `wpt/urlencoded-parser.json` holds its 35 vectors as JSON, converted from the array literal with no change to any string.

`wpt/urlsearchparams-stringifier.any.js` is upstream `url/urlsearchparams-stringifier.any.js`. It is JavaScript kept as data; its vectors are transcribed by hand.

`wpt/urlsearchparams-constructor.any.js` is upstream `url/urlsearchparams-constructor.any.js` at commit a8769aaf150334be165646537256a768dc4e0fd1. It is JavaScript kept as data; the cases that construct from a string are in `form/vectors.json`.

## golang/go

Repository: https://github.com/golang/go at commit 203c30e5a71d9c7be4c271af79364a1120c6c541. Licence: BSD-3-Clause (see LICENSE upstream).

`go/mediatype_test.go` is upstream `src/mime/mediatype_test.go`. It holds RFC 2231 parameter and continuation vectors, including cases from the tc2231 suite.

`go/parse_query_tests.go` is extracted from upstream `src/net/url/url_test.go` at commit e1de35266d36783714048b8832d9eae5a830193c: the cases of `TestParseQuery`, verbatim under a comment that names their lines.

## jshttp/content-disposition

Repository: https://github.com/jshttp/content-disposition. Licence: MIT (see LICENSE upstream).

`jshttp/test.js` is upstream `test/test.js` at commit a6c81421f56f9fccf1f75e40bf715f65b0a8cbb8. The file no longer exists on the default branch, because the project moved to TypeScript in commit 4fbf7ffb56b717a666161916c235d1d42d102e32. The pinned commit is the last one that changed `test/test.js` before that move.

`jshttp/parse.spec.ts` is upstream `src/parse.spec.ts` at commit 01734c246fd5988db939e0a41083b17987126655 (tag v3.1.0, default branch head when fetched).

`jshttp/create.spec.ts` is upstream `src/create.spec.ts` at commit 01734c246fd5988db939e0a41083b17987126655.

`jshttp/format.spec.ts` is upstream `src/format.spec.ts` at commit 01734c246fd5988db939e0a41083b17987126655.

`jshttp/decode.spec.ts` is upstream `src/decode.spec.ts` at commit 01734c246fd5988db939e0a41083b17987126655.

## python/cpython

Repository: https://github.com/python/cpython at commit 4abc27aee56125fce9161eb40abba7fc8a19c84a. Licence: PSF-2.0 (Python Software Foundation License Version 2, see LICENSE upstream).

`cpython/rfc2231_tests.py` is extracted from upstream `Lib/test/test_email/test_email.py`. It keeps, verbatim and with their original indentation, the 31 test methods whose names contain "rfc2231". A comment before each method names its class and its upstream line range. The file is data and is not importable Python. Three of the methods load the upstream fixtures `Lib/test/test_email/data/msg_32.txt` and `msg_33.txt`, which are not copied here.

`cpython/parse_qsl_tests.py` is extracted from upstream `Lib/test/test_urlparse.py` at commit 9d4a35c494cb1cfd9c77c619b22bd425695316c2: the cases of `parse_qsl`, verbatim under a comment that names their lines.

## nodejs/node

Repository: https://github.com/nodejs/node. Licence: MIT (`licenses/node.txt` is the part of the upstream LICENSE that covers Node.js itself, without the licences of its bundled libraries).

`node/url-searchparams.js` is upstream `test/fixtures/url-searchparams.js` at commit afab5aba32bdf1a2d4c3a78a4bd2f3ff928b330f.

`node/test-querystring.js` is upstream `test/parallel/test-querystring.js` at commit 8cf60c5db126a3504b4abeb82143a4f0f1e11d88.

## ruby/ruby

Repository: https://github.com/ruby/ruby. Licence: BSD-2-Clause (`licenses/ruby.txt` is the upstream BSDL file), one of the two that Ruby offers.

`ruby/decode_www_form_tests.rb` is extracted from upstream `test/uri/test_common.rb` at commit 1dce0ae55a58aa11baf25e9ff92b64974e673361: the test of `URI.decode_www_form`, verbatim under a comment that names its lines.

## form/vectors.json

The cases of the form parsers of Node.js, WPT, Go, CPython and Ruby in one format, 202 in all, each with the file it is from. No string was changed, except that the `?` that `URLSearchParams` strips from the start of its argument is stripped in the WPT cases. Left out are the cases that expect something other than the WHATWG parser does:

- Go reports a `;` as an error, and Ruby reads an empty sequence, as in `a=1&&a=2`, as a pair of empty strings and refuses a name that is not ASCII.
- The cases of Node.js with `;` and `:` as the separators, and those of Ruby with a legacy charset or `isindex`, use options that `form::parse` does not have.
- The cases of WPT that construct from an object, a list or a `FormData` test no parsing.

## ada-url/url-various-datasets

Repository: https://github.com/ada-url/url-various-datasets at commit 96a6fdd1e36a98904025ed5d1efd5ac9375bc18c. Licence: MIT or Apache-2.0 (see LICENSE-MIT and LICENSE_APACHE upstream). The upstream README says the repository reshares publicly available datasets for benchmarking and that the copyright of each list should be checked before use.

The URL lists are about 26 MB, so they stay out of the repository: `fetch-urls.sh` downloads them from the pinned commit and checks each against its SHA-256.

`urls/top100.txt` is upstream `top100/top100.txt`: unique URLs from a crawl of the 100 most visited websites.

`urls/wikipedia_100k.txt` is upstream `wikipedia/wikipedia_100k.txt`: 100,000 Wikipedia article URLs from a March 2023 snapshot.

`urls/linux_files.txt` is upstream `files/linux_files.txt`: paths of the files of a Linux system, written as `file://` URLs.

`urls/kasztp.txt` is upstream `others/kasztp.txt`: test URLs that the upstream README credits to the kasztp/URL_Shortener project under the MIT licence. It starts with a UTF-8 byte order mark and has no final newline.

`others/userbait.txt` was not taken, because the upstream README lists its copyright as unknown.

## The forms

`fetch-forms.py` downloads these into `forms/`. They stay out of the repository: they are large, and recorded traffic may hold what its sites or visitors would not want copied. They have no expected results, so the tests compare parsers with each other on them.

`forms/fuzz/` holds the inputs of up to 64 KiB of the public OSS-Fuzz corpora of ada (`url_search_params`), Node.js (`querystring.parse`), h2o, curl, fasthttp, Apache httpd and nginx. OSS-Fuzz replaces them as its fuzzers run, so they are not pinned.

`forms/waf.bin` and `forms/attacks.bin` hold the queries and form bodies of the [open-appsec WAF comparison project](https://github.com/openappsec/waf-comparison-project), whose repository is under Apache-2.0: a sample of its recorded browsing of real sites, and all of its malicious requests. The project replaces its archives in place, so they are not pinned.

`forms/wat.bin` and `forms/index.bin` hold the queries of the links in the start of one WAT file, and of the URLs in the start of one index file, of the Common Crawl crawl CC-MAIN-2026-51, each checked against its SHA-256. The [terms of use of Common Crawl](https://commoncrawl.org/terms-of-use) apply.

## Which tests read what

`tests/wpt.rs` reads the four `wpt/` JSON files and transcribes the serializer vectors of `wpt/urlsearchparams-stringifier.any.js`.

`tests/structured_fields.rs` reads `sf/display-string.json`.

`tests/rfc8187.rs` transcribes the `filename*` cases of the greenbytes tc2231 suite (<http://greenbytes.de/tech/tc2231/>, with the expected results of strict RFC 8187 and of the lenient options), the examples of RFC 8187 section 3.2.3, RFC 8288 section 3.5 and RFC 7616 section 3.9.2, and the encoding cases of `go/mediatype_test.go`.

`tests/rfc2231.rs` transcribes the continuation cases of the greenbytes tc2231 suite, the examples of RFC 2231, the media type cases of `go/mediatype_test.go`, and the cases of `cpython/rfc2231_tests.py` that need no fixture file. Where Python's `email` package is more lenient than RFC 2231 section 7, as with a raw space in an extended section, the test expects the error and also checks the escaped form. The charset `ansi-x3.4-1968` of Python's `msg_33.txt` is not a registered spelling, so the test expects its octets with an unsupported charset. Python takes `charset*` and `boundary*`; RFC 2231 erratum 3269 rules that out, as Go's `mime` package does, and the tests expect them ignored.

`tests/form_vectors.rs` reads `form/vectors.json`.

`tests/url_corpus.rs` reads the four `urls/` lists and `forms/`. It is ignored by default; `cargo test --release --all-features --test url_corpus -- --ignored` runs it once both are downloaded. The fuzz job in CI starts the `text_formats` target from `forms/fuzz/`.

The `jshttp/` files are kept for reference: that library joins no continuations and keeps an extended value without a charset as raw text, so its cases are covered by the greenbytes ones above.
