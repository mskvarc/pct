//! Throughput of validation, decoding, encoding and form parsing against `pct` 4.1, `percent-encoding`, `urlencoding`
//! and `form_urlencoded`, over input lengths from 8 bytes to 64 KiB and escape densities from none to every character,
//! and over real-world URLs, their components and their query strings when the URL lists are present, where
//! `fluent-uri` and `parse-net` are compared too.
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
use sets::NOT_UNRESERVED;
use std::{borrow::Cow, fs, hint::black_box, time::Duration};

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

/// Parsing a form body of many pairs.
fn forms(c: &mut Criterion) {
    let mut group = c.benchmark_group("form_parse");
    for pairs in [4, 64, 1024] {
        let body = (0..pairs).map(|k| format!("key{k}=value+{k}%20%C3%A9")).collect::<Vec<String>>().join("&");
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

/// Validating, decoding, normalizing and encoding the URLs of the 100 most visited websites, their path segments and
/// query names and values, and their query strings as forms, parsed and serialized again, one item per call.
fn urls(c: &mut Criterion) {
    let path = format!("{}/tests/corpus/urls/top100.txt", env!("CARGO_MANIFEST_DIR"));
    let Ok(list) = fs::read_to_string(path) else {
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
    let queries: Vec<&str> = urls
        .iter()
        .filter_map(|url| url.split_once('?').map(|(_, query)| query.split_once('#').map_or(query, |(query, _)| query)))
        .collect();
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
    targets = encoding, decoding, forms, urls
}
criterion_main!(speed);
