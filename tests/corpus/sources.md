# External test corpus: sources

Every file in this directory was downloaded unchanged from a pinned upstream commit, except `cpython/rfc2231_tests.py`, which is a verbatim extract described below. The files are test data only and are never executed. Each upstream licence applies to the files taken from that repository, and `licenses/` holds a copy of each, taken from the same commit: `structured-field-tests.md`, `wpt.md`, `go.txt`, `content-disposition.txt` and `cpython.txt`. The URL lists are not in the repository, and their licences are upstream.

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

## golang/go

Repository: https://github.com/golang/go at commit 203c30e5a71d9c7be4c271af79364a1120c6c541. Licence: BSD-3-Clause (see LICENSE upstream).

`go/mediatype_test.go` is upstream `src/mime/mediatype_test.go`. It holds RFC 2231 parameter and continuation vectors, including cases from the tc2231 suite.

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

## ada-url/url-various-datasets

Repository: https://github.com/ada-url/url-various-datasets at commit 96a6fdd1e36a98904025ed5d1efd5ac9375bc18c. Licence: MIT or Apache-2.0 (see LICENSE-MIT and LICENSE_APACHE upstream). The upstream README says the repository reshares publicly available datasets for benchmarking and that the copyright of each list should be checked before use.

The URL lists are about 26 MB, so they stay out of the repository: `fetch-urls.sh` downloads them from the pinned commit and checks each against its SHA-256.

`urls/top100.txt` is upstream `top100/top100.txt`: unique URLs from a crawl of the 100 most visited websites.

`urls/wikipedia_100k.txt` is upstream `wikipedia/wikipedia_100k.txt`: 100,000 Wikipedia article URLs from a March 2023 snapshot.

`urls/linux_files.txt` is upstream `files/linux_files.txt`: paths of the files of a Linux system, written as `file://` URLs.

`urls/kasztp.txt` is upstream `others/kasztp.txt`: test URLs that the upstream README credits to the kasztp/URL_Shortener project under the MIT licence. It starts with a UTF-8 byte order mark and has no final newline.

`others/userbait.txt` was not taken, because the upstream README lists its copyright as unknown.

## Which tests read what

`tests/wpt.rs` reads the four `wpt/` JSON files and transcribes the serializer vectors of `wpt/urlsearchparams-stringifier.any.js`.

`tests/structured_fields.rs` reads `sf/display-string.json`.

`tests/rfc8187.rs` transcribes the `filename*` cases of the greenbytes tc2231 suite (<http://greenbytes.de/tech/tc2231/>, with the expected results of strict RFC 8187 and of the lenient options), the examples of RFC 8187 section 3.2.3, RFC 8288 section 3.5 and RFC 7616 section 3.9.2, and the encoding cases of `go/mediatype_test.go`.

`tests/rfc2231.rs` transcribes the continuation cases of the greenbytes tc2231 suite, the examples of RFC 2231, the media type cases of `go/mediatype_test.go`, and the cases of `cpython/rfc2231_tests.py` that need no fixture file. Where Python's `email` package is more lenient than RFC 2231 section 7, as with a raw space in an extended section, the test expects the error and also checks the escaped form. The charset `ansi-x3.4-1968` of Python's `msg_33.txt` is not a registered spelling, so the test expects its octets with an unsupported charset. Python takes `charset*` and `boundary*`; RFC 2231 erratum 3269 rules that out, as Go's `mime` package does, and the tests expect them ignored.

`tests/url_corpus.rs` reads the four `urls/` lists. It is ignored by default; `cargo test --release --test url_corpus -- --ignored` runs it once the lists are downloaded.

The `jshttp/` files are kept for reference: that library joins no continuations and keeps an extended value without a charset as raw text, so its cases are covered by the greenbytes ones above.
