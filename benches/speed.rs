//! Throughput of validation, decoding, encoding and form parsing against `pct` 4.1, `percent-encoding`, `urlencoding`
//! and `form_urlencoded`, over input lengths from 8 bytes to 64 KiB and escape densities from none to every character,
//! and over real-world URLs, their components and their query strings when the URL lists are present, where
//! `fluent-uri` and `parse-net` are compared too. Typed reading of forms is compared with `serde_urlencoded`,
//! `serde_html_form`, `serde_qs` and `serde-querystring`, on the forms that each of them reads to the value that `pct`
//! reads.
//!
//! Every input is made of ASCII letters and of characters that every compared encoder escapes, spaces or CJK
//! ideographs, so the libraries do the same work whatever their sets.

#[path = "../tests/support/sets.rs"]
mod sets;

use criterion::{BenchmarkGroup, BenchmarkId, Criterion, Throughput, criterion_group, criterion_main, measurement::WallTime};
use fluent_uri::pct_enc::{EStr, EString, Encoder as FluentEncoder, Table, encoder::Query};
use parse_net::{
    SliceSink,
    percent::{self as parse_net_percent, EncodeSet, HexCase},
};
use pct::{Pct, form, rfc3986, whatwg};
use pct4::{PctStr, PctString, UriReserved};
use percent_encoding::{AsciiSet, CONTROLS, percent_decode, percent_decode_str, utf8_percent_encode};
use serde::Deserialize;
use serde_querystring::ParseMode;
use sets::NOT_UNRESERVED;
use std::{borrow::Cow, collections::HashMap, fs, hint::black_box, ops::Range, time::Duration};

/// The WHATWG component percent-encode set as `percent-encoding` builds it.
const COMPONENT: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'`')
    .add(b'{')
    .add(b'}')
    .add(b'/')
    .add(b':')
    .add(b';')
    .add(b'=')
    .add(b'@')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'^')
    .add(b'|')
    .add(b'$')
    .add(b'%')
    .add(b'&')
    .add(b'+')
    .add(b',');

/// RFC 3986 `unreserved` kept and everything else escaped, as `fluent-uri` builds an encoder.
struct Unreserved;

impl FluentEncoder for Unreserved {
    const TABLE: &'static Table = &Table::new(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~").or_pct_encoded();
}

/// Input lengths in bytes: short components, where calls are latency-bound, up to bulk data.
const LENGTHS: [usize; 6] = [8, 16, 32, 256, 4096, 65_536];

/// Escape densities in percent of characters.
const DENSITIES: [u64; 4] = [0, 5, 33, 100];

/// Text of about `len` bytes in which `density` percent of the characters are `escaped`, from a fixed pseudo-random
/// sequence.
fn text(len: usize, density: u64, escaped: char) -> String {
    let mut state = 0x853c_49e6_748f_ea9b_u64;
    let mut out = String::with_capacity(len + 4);
    while out.len() < len {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        if (state >> 33) % 100 < density {
            out.push(escaped);
        } else {
            out.push(char::from(b'a' + u8::try_from((state >> 40) % 26).unwrap_or(0)));
        }
    }
    out
}

/// The benchmark configuration: short runs, since the matrix is large and the kernels are steady.
fn config() -> Criterion {
    Criterion::default()
        .warm_up_time(Duration::from_millis(300))
        .measurement_time(Duration::from_secs(1))
        .sample_size(20)
}

/// The inputs of the matrix with their identifiers: every length and density of ASCII with spaces to escape, and CJK
/// at two lengths.
fn matrix() -> Vec<(String, String)> {
    let mut inputs = Vec::new();
    for len in LENGTHS {
        for density in DENSITIES {
            inputs.push((format!("ascii/{len}/{density}"), text(len, density, ' ')));
        }
    }
    for len in [32, 4096] {
        inputs.push((format!("cjk/{len}/100"), text(len, 100, '漢')));
    }
    inputs
}

/// Runs `run` on `input` as the benchmark `name` with the parameter `id` in `group`, `bytes` long.
fn bench<I: ?Sized, O>(group: &mut BenchmarkGroup<'_, WallTime>, name: &str, id: &str, bytes: usize, input: &I, mut run: impl FnMut(&I) -> O) {
    group.throughput(Throughput::Bytes(u64::try_from(bytes).unwrap_or(u64::MAX)));
    group.bench_with_input(BenchmarkId::new(name, id), input, |bencher, input| bencher.iter(|| run(black_box(input))));
}

/// Encoding text, to a `String` and to a caller's buffer.
fn encoding(c: &mut Criterion) {
    let mut group = c.benchmark_group("encode");
    for (id, text) in matrix() {
        let mut buffer = vec![0; whatwg::COMPONENT.encoded_len(&text)];
        bench(&mut group, "pct5", &id, text.len(), text.as_str(), |text| {
            whatwg::COMPONENT.encode(text).to_string()
        });
        bench(&mut group, "pct5_slice", &id, text.len(), text.as_str(), |text| {
            whatwg::COMPONENT.encode_to_slice(text, &mut buffer).unwrap_or(0)
        });
        bench(&mut group, "percent_encoding", &id, text.len(), text.as_str(), |text| {
            utf8_percent_encode(text, COMPONENT).to_string()
        });
        bench(&mut group, "urlencoding", &id, text.len(), text.as_str(), |text| {
            urlencoding::encode(text).into_owned()
        });
        bench(&mut group, "pct4", &id, text.len(), text.as_str(), |text| {
            PctString::encode(text.chars(), UriReserved::Any).into_string()
        });
    }
    group.finish();
}

/// Validating and decoding encoded text.
fn decoding(c: &mut Criterion) {
    let inputs: Vec<(String, String)> = matrix()
        .into_iter()
        .map(|(id, text)| (id, whatwg::COMPONENT.encode(&text).to_string()))
        .collect();
    let mut validate = c.benchmark_group("validate");
    for (id, encoded) in &inputs {
        bench(&mut validate, "pct5", id, encoded.len(), encoded.as_str(), |encoded| Pct::new(encoded).is_ok());
        bench(&mut validate, "pct4", id, encoded.len(), encoded.as_str(), |encoded| {
            PctStr::new(encoded).is_ok()
        });
    }
    validate.finish();
    let mut decode = c.benchmark_group("decode");
    for (id, encoded) in &inputs {
        let mut buffer = vec![0; encoded.len()];
        bench(&mut decode, "pct5", id, encoded.len(), encoded.as_str(), |encoded| {
            Pct::new(encoded).map(|pct| pct.decode().into_owned())
        });
        bench(&mut decode, "pct5_slice", id, encoded.len(), encoded.as_str(), |encoded| {
            Pct::new(encoded).map(|pct| pct.decode_to_slice(&mut buffer))
        });
        bench(&mut decode, "pct5_one_pass", id, encoded.len(), encoded.as_str(), |encoded| {
            pct::decode(encoded).map(Cow::into_owned)
        });
        bench(&mut decode, "pct5_lenient", id, encoded.len(), encoded.as_str(), |encoded| {
            pct::decode_lenient(encoded.as_bytes()).into_bytes().into_owned()
        });
        bench(&mut decode, "percent_encoding", id, encoded.len(), encoded.as_str(), |encoded| {
            Cow::<[u8]>::from(percent_decode(encoded.as_bytes())).into_owned()
        });
        bench(&mut decode, "urlencoding", id, encoded.len(), encoded.as_str(), |encoded| {
            urlencoding::decode_binary(encoded.as_bytes()).into_owned()
        });
        bench(&mut decode, "pct4", id, encoded.len(), encoded.as_str(), |encoded| {
            PctStr::new(encoded).map(PctStr::decode).ok()
        });
    }
    decode.finish();
}

/// A form body of one pair for each number of `numbers`, its value with a `+` and two escapes.
fn body(numbers: Range<usize>) -> String {
    numbers.map(|k| format!("key{k}=value+{k}%20%C3%A9")).collect::<Vec<String>>().join("&")
}

/// Parsing a form body of many pairs.
fn forms(c: &mut Criterion) {
    let mut group = c.benchmark_group("form_parse");
    for pairs in [4, 64, 1024] {
        let body = body(0..pairs);
        let id = pairs.to_string();
        bench(&mut group, "pct5", &id, body.len(), body.as_bytes(), |body| {
            form::parse(body)
                .map(|(name, value)| name.decode_utf8_lossy().len() + value.decode_utf8_lossy().len())
                .sum::<usize>()
        });
        bench(&mut group, "pct5_bytes", &id, body.len(), body.as_bytes(), |body| {
            form::parse(body).map(|(name, value)| name.decode().len() + value.decode().len()).sum::<usize>()
        });
        bench(&mut group, "form_urlencoded", &id, body.len(), body.as_bytes(), |body| {
            form_urlencoded::parse(body).map(|(name, value)| name.len() + value.len()).sum::<usize>()
        });
    }
    group.finish();
}

/// A crate that reads a form into a typed value.
trait Reader {
    /// The name of the crate in the benchmark identifiers.
    const NAME: &'static str;

    /// `body` read as a `T`, or `None` where the crate refuses it.
    fn read<'de, T: Deserialize<'de>>(body: &'de str) -> Option<T>;
}

/// `pct::form::from_str`.
struct Pct5;

impl Reader for Pct5 {
    const NAME: &'static str = "pct5";

    fn read<'de, T: Deserialize<'de>>(body: &'de str) -> Option<T> {
        form::from_str(body).ok()
    }
}

/// `serde_urlencoded::from_str`, which reads no lists.
struct SerdeUrlencoded;

impl Reader for SerdeUrlencoded {
    const NAME: &'static str = "serde_urlencoded";

    fn read<'de, T: Deserialize<'de>>(body: &'de str) -> Option<T> {
        serde_urlencoded::from_str(body).ok()
    }
}

/// `serde_html_form::from_str`.
struct SerdeHtmlForm;

impl Reader for SerdeHtmlForm {
    const NAME: &'static str = "serde_html_form";

    fn read<'de, T: Deserialize<'de>>(body: &'de str) -> Option<T> {
        serde_html_form::from_str(body).ok()
    }
}

/// `serde_qs::from_str`, which reads a struct or a map and takes `[` and `]` in a name as nesting.
struct SerdeQs;

impl Reader for SerdeQs {
    const NAME: &'static str = "serde_qs";

    fn read<'de, T: Deserialize<'de>>(body: &'de str) -> Option<T> {
        serde_qs::from_str(body).ok()
    }
}

/// `serde_querystring::from_str` in its mode of one value for each name, which reads a struct or a map.
struct SerdeQuerystring;

impl Reader for SerdeQuerystring {
    const NAME: &'static str = "serde_querystring";

    fn read<'de, T: Deserialize<'de>>(body: &'de str) -> Option<T> {
        serde_querystring::from_str(body, ParseMode::UrlEncoded).ok()
    }
}

/// `serde_querystring::from_str` in its mode of lists from repeated names.
struct SerdeQuerystringLists;

impl Reader for SerdeQuerystringLists {
    const NAME: &'static str = "serde_querystring";

    fn read<'de, T: Deserialize<'de>>(body: &'de str) -> Option<T> {
        serde_querystring::from_str(body, ParseMode::Duplicate).ok()
    }
}

/// How a search orders what it finds.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Sort {
    /// The newest first.
    Newest,
    /// The oldest first.
    Oldest,
}

/// A search with a member of each kind that one value reads as: text, which is a `Q`, numbers, a flag and a choice.
#[derive(Debug, PartialEq, Deserialize)]
struct Search<Q> {
    /// The text to search for.
    q: Q,
    /// The page, which a form may leave out.
    page: Option<u32>,
    /// The number of results on a page.
    limit: u32,
    /// The order of the results.
    sort: Sort,
    /// Whether the text must match as it is written.
    exact: bool,
}

/// A search whose tags and identifiers are lists, each read from a name that the form repeats.
#[derive(Debug, PartialEq, Deserialize)]
struct Tagged {
    /// The text to search for.
    q: String,
    /// The tags, as text.
    tag: Vec<String>,
    /// The identifiers, as numbers.
    id: Vec<u32>,
}

/// Where a reader of a feed goes on: two long numbers, a time in milliseconds and an identifier of 19 digits.
#[derive(Debug, PartialEq, Deserialize)]
struct Resume {
    /// The time of the last item read.
    since: u64,
    /// The identifier of the last item read.
    cursor: u64,
}

/// What a page reads from a query string that holds other names too: five of the names that the URL list writes
/// most often.
#[derive(Debug, PartialEq, Deserialize)]
struct Visit {
    /// Where the visit came from.
    trk: Option<String>,
    /// The language of the page.
    hl: Option<String>,
    /// The place of a result in a list.
    position: Option<u32>,
    /// The number of a page of results.
    #[serde(rename = "pageNum")]
    page: Option<u32>,
    /// A title.
    title: Option<String>,
}

/// Whether `R` reads `body` as a `T`, and to the value that `pct` reads.
fn agrees<'de, R: Reader, T: Deserialize<'de> + PartialEq>(body: &'de str) -> bool {
    let read = R::read::<T>(body);
    read.is_some() && read == Pct5::read(body)
}

/// Benchmarks `R` reading each of `bodies` as a `T` under `id`.
fn reads<'de, R: Reader, T: Deserialize<'de>>(group: &mut BenchmarkGroup<'_, WallTime>, id: &str, bodies: &[&'de str]) {
    let bytes = bodies.iter().map(|body| body.len()).sum();
    bench(group, R::NAME, id, bytes, bodies, |bodies| {
        bodies.iter().copied().filter_map(R::read::<T>).map(black_box).count()
    });
}

/// Benchmarks `pct` and each crate `$reader` reading as a `$type`, under `$id` in `$group`, those of `$bodies` that
/// every one of them reads to the same value.
macro_rules! compare {
    ($group:expr, $id:expr, $bodies:expr, $type:ty, [$($reader:ty),+]) => {{
        let bodies: Vec<&str> = $bodies.iter().copied()$(.filter(|&body| agrees::<$reader, $type>(body)))+.collect();
        assert!(!bodies.is_empty(), "no form of {} reads the same with every crate", $id);
        reads::<Pct5, $type>($group, $id, &bodies);
        $(reads::<$reader, $type>($group, $id, &bodies);)+
    }};
}

/// Compares the crates on a `T` of one value for each name, which every one of them reads.
fn values<'de, T: Deserialize<'de> + PartialEq>(group: &mut BenchmarkGroup<'_, WallTime>, id: &str, bodies: &[&'de str]) {
    compare!(group, id, bodies, T, [SerdeUrlencoded, SerdeHtmlForm, SerdeQs, SerdeQuerystring]);
}

/// Compares the crates on a `T` with lists from repeated names, which `serde_urlencoded` does not read.
fn lists<'de, T: Deserialize<'de> + PartialEq>(group: &mut BenchmarkGroup<'_, WallTime>, id: &str, bodies: &[&'de str]) {
    compare!(group, id, bodies, T, [SerdeHtmlForm, SerdeQs, SerdeQuerystringLists]);
}

/// Compares the crates on a list of pairs, which `serde_qs` and `serde-querystring` do not read.
fn pairs(group: &mut BenchmarkGroup<'_, WallTime>, id: &str, bodies: &[&str]) {
    compare!(group, id, bodies, Vec<(String, String)>, [SerdeUrlencoded, SerdeHtmlForm]);
}

/// Reading a form into a typed value: a struct of one value for each name, with its text owned and lent, the same
/// struct among 32 pairs under other names, lists from repeated names, two long numbers, and of a generated body a
/// map, a list of pairs and a map of lists, whose 32 names each come twice. Where the URL list is present, its 7,063
/// query strings are read too, one per call: as a struct that knows few of their names, as a map, as a map of
/// lists and as a list of pairs, each without the query strings that some crate refuses or reads to another value.
fn reading(c: &mut Criterion) {
    /// A search with nothing to decode.
    const PLAIN: &str = "q=simd&page=2&limit=20&sort=newest&exact=true";
    /// A search whose text needs decoding.
    const ESCAPED: &str = "q=percent-encoding+%26+forms&page=2&limit=20&sort=newest&exact=true";
    let mut group = c.benchmark_group("form_read");
    values::<Search<String>>(&mut group, "struct/plain", &[PLAIN]);
    values::<Search<String>>(&mut group, "struct/escaped", &[ESCAPED]);
    let sparse = format!("{}&{PLAIN}&{}", body(0..16), body(16..32));
    values::<Search<String>>(&mut group, "struct/sparse", &[&sparse]);
    values::<Search<&str>>(&mut group, "lent/plain", &[PLAIN]);
    for count in [3, 64] {
        let repeated = (0..count).map(|k| format!("tag=tag{k}&id={k}")).collect::<Vec<String>>().join("&");
        let listed = format!("q=simd&{repeated}");
        lists::<Tagged>(&mut group, &format!("lists/{count}"), &[&listed]);
    }
    values::<Resume>(&mut group, "struct/ids", &["since=1700000000000&cursor=9007199254740993123"]);
    let many = body(0..64);
    values::<HashMap<String, String>>(&mut group, "map/64", &[&many]);
    pairs(&mut group, "pairs/64", &[&many]);
    let twice = format!("{0}&{0}", body(0..32));
    lists::<HashMap<String, Vec<String>>>(&mut group, "map/lists", &[&twice]);
    if let Some(list) = top100() {
        let urls: Vec<&str> = list.lines().take(20_000).collect();
        let queries = queries(&urls);
        values::<Visit>(&mut group, "struct/top100", &queries);
        values::<HashMap<String, String>>(&mut group, "map/top100", &queries);
        lists::<HashMap<String, Vec<String>>>(&mut group, "lists/top100", &queries);
        pairs(&mut group, "pairs/top100", &queries);
    }
    group.finish();
}

/// The URLs of the 100 most visited websites, one to a line, where the list is present.
fn top100() -> Option<String> {
    fs::read_to_string(format!("{}/tests/corpus/urls/top100.txt", env!("CARGO_MANIFEST_DIR"))).ok()
}

/// The query strings of `urls`, without the fragments.
fn queries<'a>(urls: &[&'a str]) -> Vec<&'a str> {
    urls.iter()
        .filter_map(|url| url.split_once('?').map(|(_, query)| query.split_once('#').map_or(query, |(query, _)| query)))
        .collect()
}

/// Validating, decoding, normalizing and encoding the URLs of the 100 most visited websites, their path segments and
/// query names and values, and their query strings as forms, parsed and serialized again, one item per call.
fn urls(c: &mut Criterion) {
    let Some(list) = top100() else {
        return;
    };
    let urls: Vec<&str> = list.lines().take(20_000).collect();
    let mut group = c.benchmark_group("urls");
    whole_urls(&mut group, &urls);
    url_parts(&mut group, &urls);
    url_components(&mut group, &urls);
    url_queries(&mut group, &urls);
    group.finish();
}

/// The URLs themselves, `top100`.
fn whole_urls(group: &mut BenchmarkGroup<'_, WallTime>, urls: &[&str]) {
    // The URLs that every compared validator accepts, all but one, so that every crate decodes the same text.
    let urls: Vec<&str> = urls
        .iter()
        .copied()
        .filter(|url| Pct::new(url).is_ok() && PctStr::new(url).is_ok() && parse_net_percent::validate(url.as_bytes()).is_ok())
        .collect();
    let urls = urls.as_slice();
    let bytes = urls.iter().map(|url| url.len()).sum();
    let mut buffer = vec![0; urls.iter().map(|url| url.len()).max().unwrap_or(0)];
    bench(group, "pct5_decode", "top100", bytes, urls, |urls| {
        urls.iter().filter_map(|url| Pct::new(url).ok()).map(|pct| pct.decode().len()).sum::<usize>()
    });
    bench(group, "pct5_one_pass", "top100", bytes, urls, |urls| {
        urls.iter().filter_map(|url| pct::decode(url).ok()).map(|decoded| decoded.len()).sum::<usize>()
    });
    bench(group, "pct5_lenient", "top100", bytes, urls, |urls| {
        urls.iter().map(|url| pct::decode_lenient(url).into_bytes().len()).sum::<usize>()
    });
    bench(group, "pct5_decode_slice", "top100", bytes, urls, |urls| {
        urls.iter()
            .filter_map(|url| Pct::new(url).ok())
            .map(|pct| pct.decode_to_slice(&mut buffer).unwrap_or(0))
            .sum::<usize>()
    });
    bench(group, "percent_encoding_decode", "top100", bytes, urls, |urls| {
        urls.iter().map(|url| Cow::<[u8]>::from(percent_decode(url.as_bytes())).len()).sum::<usize>()
    });
    bench(group, "parse_net_decode", "top100", bytes, urls, |urls| {
        urls.iter()
            .filter(|url| parse_net_percent::validate(url.as_bytes()).is_ok())
            .map(|url| parse_net_percent::decode_into(url.as_bytes(), &mut buffer).map_or(0, <[u8]>::len))
            .sum::<usize>()
    });
    bench(group, "pct4_decode", "top100", bytes, urls, |urls| {
        urls.iter().filter_map(|url| PctStr::new(url).ok()).map(|pct| pct.decode().len()).sum::<usize>()
    });
    bench(group, "pct5_normalize", "top100", bytes, urls, |urls| {
        urls.iter().filter_map(|url| Pct::new(url).ok()).map(|pct| pct.normalize().len()).sum::<usize>()
    });
    bench(group, "pct5_encode", "top100", bytes, urls, |urls| {
        urls.iter().map(|url| whatwg::COMPONENT.encode(url).to_string().len()).sum::<usize>()
    });
    bench(group, "percent_encoding_encode", "top100", bytes, urls, |urls| {
        urls.iter().map(|url| utf8_percent_encode(url, COMPONENT).to_string().len()).sum::<usize>()
    });
}

/// The path segments and query names and values of the URLs as written, `top100_parts`, and those with an escape,
/// `top100_escaped_parts`.
fn url_parts(group: &mut BenchmarkGroup<'_, WallTime>, urls: &[&str]) {
    // The parts that every compared validator accepts, 99.9% of them, so that every crate decodes the same text.
    let parts: Vec<&str> = parts(urls)
        .into_iter()
        .filter(|part| Pct::new_in(part, &rfc3986::QUERY).is_ok() && EStr::<Query>::new(part).is_some() && parse_net_percent::validate(part.as_bytes()).is_ok())
        .collect();
    let escaped: Vec<&str> = parts.iter().copied().filter(|part| part.contains('%')).collect();
    let mut buffer = vec![0; parts.iter().map(|part| part.len()).max().unwrap_or(0)];
    for (id, parts) in [("top100_parts", parts.as_slice()), ("top100_escaped_parts", escaped.as_slice())] {
        let bytes = parts.iter().map(|part| part.len()).sum();
        bench(group, "pct5_decode", id, bytes, parts, |parts| {
            parts.iter().filter_map(|part| Pct::new(part).ok()).map(|pct| pct.decode().len()).sum::<usize>()
        });
        bench(group, "pct5_one_pass", id, bytes, parts, |parts| {
            parts
                .iter()
                .filter_map(|part| pct::decode(part).ok())
                .map(|decoded| decoded.len())
                .sum::<usize>()
        });
        bench(group, "pct5_lenient", id, bytes, parts, |parts| {
            parts.iter().map(|part| pct::decode_lenient(part).into_bytes().len()).sum::<usize>()
        });
        bench(group, "percent_encoding_decode", id, bytes, parts, |parts| {
            parts.iter().map(|part| Cow::<[u8]>::from(percent_decode(part.as_bytes())).len()).sum::<usize>()
        });
        if id != "top100_parts" {
            continue;
        }
        bench(group, "pct5_query_decode", id, bytes, parts, |parts| {
            parts
                .iter()
                .filter_map(|part| Pct::new_in(part, &rfc3986::QUERY).ok())
                .map(|pct| pct.decode().len())
                .sum::<usize>()
        });
        bench(group, "fluent_uri_decode", id, bytes, parts, |parts| {
            parts
                .iter()
                .filter_map(|part| EStr::<Query>::new(part))
                .map(|part| part.decode().to_bytes().len())
                .sum::<usize>()
        });
        bench(group, "pct5_decode_slice", id, bytes, parts, |parts| {
            parts
                .iter()
                .filter_map(|part| Pct::new(part).ok())
                .map(|pct| pct.decode_to_slice(&mut buffer).unwrap_or(0))
                .sum::<usize>()
        });
        bench(group, "parse_net_decode", id, bytes, parts, |parts| {
            parts
                .iter()
                .filter(|part| parse_net_percent::validate(part.as_bytes()).is_ok())
                .map(|part| parse_net_percent::decode_into(part.as_bytes(), &mut buffer).map_or(0, <[u8]>::len))
                .sum::<usize>()
        });
        bench(group, "urlencoding_decode", id, bytes, parts, |parts| {
            parts.iter().map(|part| urlencoding::decode_binary(part.as_bytes()).len()).sum::<usize>()
        });
    }
}

/// The parts of the URLs, decoded, encoded with RFC 3986 `unreserved` kept, `top100_components`.
fn url_components(group: &mut BenchmarkGroup<'_, WallTime>, urls: &[&str]) {
    let components = components(urls);
    let bytes = components.iter().map(String::len).sum();
    let longest = components.iter().map(String::len).max().unwrap_or(0);
    let components = components.as_slice();
    let mut buffer = vec![0; 3 * longest];
    let not_unreserved = (0..=u8::MAX)
        .filter(|byte| !(byte.is_ascii_alphanumeric() || b"-._~".contains(byte)))
        .fold(EncodeSet::empty(), EncodeSet::add);
    bench(group, "pct5_encode", "top100_components", bytes, components, |components| {
        components
            .iter()
            .map(|text| rfc3986::UNRESERVED.encoder().encode(text).into_cow().len())
            .sum::<usize>()
    });
    bench(group, "pct5_encode_slice", "top100_components", bytes, components, |components| {
        components
            .iter()
            .map(|text| rfc3986::UNRESERVED.encoder().encode_to_slice(text, &mut buffer).unwrap_or(0))
            .sum::<usize>()
    });
    let mut string = String::with_capacity(3 * longest);
    bench(group, "pct5_encode_into", "top100_components", bytes, components, |components| {
        components
            .iter()
            .map(|text| {
                string.clear();
                rfc3986::UNRESERVED.encoder().encode_into(text, &mut string);
                string.len()
            })
            .sum::<usize>()
    });
    bench(group, "pct5_encoded_len", "top100_components", bytes, components, |components| {
        components.iter().map(|text| rfc3986::UNRESERVED.encoder().encoded_len(text)).sum::<usize>()
    });
    bench(group, "percent_encoding_encode", "top100_components", bytes, components, |components| {
        components
            .iter()
            .map(|text| Cow::<str>::from(utf8_percent_encode(text, NOT_UNRESERVED)).len())
            .sum::<usize>()
    });
    bench(group, "urlencoding_encode", "top100_components", bytes, components, |components| {
        components.iter().map(|text| urlencoding::encode(text).len()).sum::<usize>()
    });
    bench(group, "fluent_uri_encode", "top100_components", bytes, components, |components| {
        components
            .iter()
            .map(|text| {
                let mut encoded = EString::<Unreserved>::new();
                encoded.encode_str::<Unreserved>(text);
                encoded.as_estr().len()
            })
            .sum::<usize>()
    });
    bench(group, "parse_net_encode", "top100_components", bytes, components, |components| {
        components
            .iter()
            .map(|text| {
                let mut out = SliceSink::new(&mut buffer);
                parse_net_percent::encode(text.as_bytes(), &not_unreserved, HexCase::Upper, &mut out).map_or(0, |()| out.written().len())
            })
            .sum::<usize>()
    });
}

/// The query strings of the URLs, parsed as forms and every name and value decoded, `top100_queries`, and those pairs
/// serialized again, `top100_query_pairs`.
fn url_queries(group: &mut BenchmarkGroup<'_, WallTime>, urls: &[&str]) {
    let queries = queries(urls);
    let bytes = queries.iter().map(|query| query.len()).sum();
    let queries = queries.as_slice();
    bench(group, "pct5_form", "top100_queries", bytes, queries, |queries| {
        queries
            .iter()
            .flat_map(|query| form::parse(query))
            .map(|(name, value)| name.decode_utf8_lossy().len() + value.decode_utf8_lossy().len())
            .sum::<usize>()
    });
    bench(group, "pct5_form_bytes", "top100_queries", bytes, queries, |queries| {
        queries
            .iter()
            .flat_map(|query| form::parse(query))
            .map(|(name, value)| name.decode().len() + value.decode().len())
            .sum::<usize>()
    });
    bench(group, "form_urlencoded", "top100_queries", bytes, queries, |queries| {
        queries
            .iter()
            .flat_map(|query| form_urlencoded::parse(query.as_bytes()))
            .map(|(name, value)| name.len() + value.len())
            .sum::<usize>()
    });
    let pairs: Vec<Vec<(String, String)>> = queries
        .iter()
        .map(|query| {
            form::parse(query)
                .map(|(name, value)| (name.decode_utf8_lossy().into_owned(), value.decode_utf8_lossy().into_owned()))
                .collect()
        })
        .collect();
    let bytes = pairs.iter().flatten().map(|(name, value)| name.len() + value.len()).sum();
    let pairs = pairs.as_slice();
    let mut body = String::with_capacity(3 * queries.iter().map(|query| query.len()).max().unwrap_or(0));
    bench(group, "pct5_serialize", "top100_query_pairs", bytes, pairs, |pairs| {
        pairs
            .iter()
            .map(|pairs| {
                body.clear();
                form::Serializer::new(&mut body).extend_pairs(pairs.iter().map(|(name, value)| (name, value)));
                body.len()
            })
            .sum::<usize>()
    });
    bench(group, "form_urlencoded_serialize", "top100_query_pairs", bytes, pairs, |pairs| {
        pairs
            .iter()
            .map(|pairs| {
                body.clear();
                form_urlencoded::Serializer::new(&mut body).extend_pairs(pairs);
                body.len()
            })
            .sum::<usize>()
    });
}

/// The path segments and query names and values of `urls`, as written.
fn parts<'a>(urls: &[&'a str]) -> Vec<&'a str> {
    let mut parts = Vec::new();
    for url in urls {
        let rest = url.split_once("://").map_or(*url, |(_, rest)| rest);
        let rest = rest.split_once('#').map_or(rest, |(rest, _)| rest);
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        parts.extend(path.split('/').skip(1).chain(query.split(['&', '='])).filter(|part| !part.is_empty()));
    }
    parts
}

/// The parts of `urls`, decoded: the text a program holds before it encodes a component.
fn components(urls: &[&str]) -> Vec<String> {
    parts(urls)
        .into_iter()
        .map(|part| percent_decode_str(part).decode_utf8_lossy().into_owned())
        .collect()
}

criterion_group! {
    name = speed;
    config = config();
    targets = encoding, decoding, forms, reading, urls
}
criterion_main!(speed);
