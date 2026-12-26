"""Downloads real and hostile forms for tests/url_corpus.rs and for the seeds of the `text_formats` fuzz target.

    python3 -I tests/corpus/fetch-forms.py [fuzz] [waf] [attacks] [wat] [index]

Without an argument it fetches every part into tests/corpus/forms, which is not in the repository:

- fuzz: the public OSS-Fuzz corpora of other parsers of URLs and query strings, one file per input.
- waf: queries and form bodies of recorded browsing, from every fifth small file of open-appsec's 1.2 GB archive, of
  which only those files are downloaded.
- attacks: the queries of open-appsec's malicious requests: injections, path traversals and script payloads.
- wat: the queries of the links in the first 40 MiB of one Common Crawl WAT file, as the pages write them.
- index: the queries of the URLs in the first 60 MiB of one Common Crawl index file.

The tests compare parsers with each other on these inputs, so an input needs no expected result. OSS-Fuzz and open-appsec
replace their files in place, so those have no checksum here; the Common Crawl parts
are pinned.
"""

import concurrent.futures
import hashlib
import io
import json
import pathlib
import shutil
import struct
import sys
import time
import urllib.request
import zipfile
import zlib

FORMS = pathlib.Path(__file__).resolve().parent / "forms"

OSS_FUZZ = "https://storage.googleapis.com/{}-backup.clusterfuzz-external.appspot.com/corpus/libFuzzer/{}/public.zip"
FUZZERS = [
    ("ada-url", "ada-url_url_search_params"),
    ("nodejs", "nodejs_fuzz_querystring_parse"),
    ("h2o", "h2o_h2o-fuzzer-url"),
    ("curl", "curl_fuzz_url"),
    ("fasthttp", "fasthttp_fuzzURIParse"),
    ("apache-httpd", "apache-httpd_fuzz_uri"),
    ("nginx", "nginx_http_request_fuzzer"),
]
# The longest input kept, in bytes.
LONGEST = 1 << 16

WAF = "https://downloads.openappsec.io/waf-comparison-project/legitimate.zip"
ATTACKS = "https://downloads.openappsec.io/waf-comparison-project/malicious.zip"

WAT = (
    "https://data.commoncrawl.org/crawl-data/CC-MAIN-2026-51/segments/1796106874220.62/wat/"
    "CC-MAIN-20261201074856-20261201104856-00000.warc.wat.gz"
)
WAT_BYTES = 40 << 20
WAT_SHA256 = "6b0098af1950f7c77f06d6c33e0ed03cb336f6fe45c55b0c793b61c30c9c0448"

INDEX = "https://data.commoncrawl.org/cc-index/collections/CC-MAIN-2026-51/indexes/cdx-00000.gz"
INDEX_BYTES = 60 << 20
INDEX_SHA256 = "ff10ccb108f014e31463f54fa97a24a1c20cf6d62ac4e4851a4fcb6549d25503"


def fetch(url, span=None):
    """The bytes of `url`, or those of the inclusive range `span` of it, tried four times."""
    headers = {"Range": "bytes={}-{}".format(*span)} if span else {}
    for wait in (1, 4, 10, None):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=60) as answer:
                if span and answer.status != 206:
                    raise OSError(f"{url}: no range, status {answer.status}")
                return answer.read()
        except OSError:
            if wait is None:
                raise
            time.sleep(wait)


def query(url):
    """The query of `url` as bytes, without the fragment, or nothing."""
    return url.encode("utf-8", "surrogatepass").partition(b"#")[0].partition(b"?")[2]


def write(name, inputs):
    """Writes the distinct `inputs` that are not empty to `name`, each after its length in four bytes, low byte first."""
    inputs = sorted(set(inputs) - {b""})
    with open(FORMS / name, "wb") as out:
        for data in inputs:
            out.write(struct.pack("<I", len(data)) + data)
    print(f"{name}: {len(inputs)} forms")


def fuzz(pool):
    """Unpacks the OSS-Fuzz corpora into one file per distinct input, named by its SHA-256."""
    out = FORMS / "fuzz"
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir()
    for archive in pool.map(lambda names: fetch(OSS_FUZZ.format(*names)), FUZZERS):
        with zipfile.ZipFile(io.BytesIO(archive)) as corpus:
            for entry in corpus.infolist():
                if not entry.is_dir() and entry.file_size <= LONGEST:
                    data = corpus.read(entry)
                    (out / hashlib.sha256(data).hexdigest()).write_bytes(data)
    print(f"fuzz: {sum(1 for _ in out.iterdir())} forms")


def member(entry):
    """The content of one file of the open-appsec archive, by a request for its part alone."""
    # The local header is 30 bytes, then the name and an extra field whose length only the header itself gives.
    start = entry.header_offset
    data = fetch(WAF, (start, start + 30 + len(entry.filename) + 1024 + entry.compress_size))
    name, extra = struct.unpack("<HH", data[26:30])
    begin = 30 + name + extra
    content = zlib.decompress(data[begin : begin + entry.compress_size], -15)
    if zlib.crc32(content) != entry.CRC:
        raise OSError(f"{entry.filename}: wrong checksum")
    return content


def waf(pool):
    """Keeps the queries and the urlencoded bodies of the recorded requests."""
    with urllib.request.urlopen(urllib.request.Request(WAF, method="HEAD"), timeout=60) as answer:
        size = int(answer.headers["Content-Length"])
    # The directory of the archive is at its end; zipfile finds it there and corrects its offsets for the missing start.
    tail = 1 << 20
    directory = zipfile.ZipFile(io.BytesIO(fetch(WAF, (size - tail, size - 1)))).infolist()
    entries = [e for e in directory if e.filename.endswith(".json") and e.compress_size <= 1 << 20 and e.compress_type == 8]
    for entry in entries:
        entry.header_offset += size - tail
    forms = []
    for content in pool.map(member, sorted(entries, key=lambda entry: entry.filename)[::5]):
        for request in json.loads(content):
            forms.append(query(request["url"]))
            kinds = [value for name, value in (request.get("headers") or {}).items() if name.lower() == "content-type"]
            body = request.get("data")
            if isinstance(body, str) and "urlencoded" in str(kinds):
                forms.append(body.encode("utf-8", "surrogatepass"))
    write("waf.bin", forms)


def attacks(_pool):
    """Keeps the queries and the bodies of the malicious requests."""
    forms = []
    with zipfile.ZipFile(io.BytesIO(fetch(ATTACKS))) as archive:
        for name in archive.namelist():
            if name.endswith(".json"):
                for request in json.loads(archive.read(name)):
                    forms.append(query(request["url"]))
                    forms.append((request.get("data") or "").encode("utf-8", "surrogatepass"))
    write("attacks.bin", forms)


def members(url, size, digest):
    """The gzip members in the first `size` bytes of `url`, whose SHA-256 is `digest`, without the last one, which is cut."""
    data = fetch(url, (0, size - 1))
    if hashlib.sha256(data).hexdigest() != digest:
        raise OSError(f"{url}: wrong checksum")
    while data:
        stream = zlib.decompressobj(31)
        content = stream.decompress(data)
        data = stream.unused_data
        if not stream.eof:
            break
        yield content


def wat(_pool):
    """Keeps the queries of the links that the Common Crawl WAT file lists."""
    forms = []
    for record in members(WAT, WAT_BYTES, WAT_SHA256):
        body = record.partition(b"\r\n\r\n")[2].strip()
        if not body.startswith(b"{"):
            continue
        html = json.loads(body).get("Envelope", {}).get("Payload-Metadata", {})
        html = html.get("HTTP-Response-Metadata", {}).get("HTML-Metadata", {})
        head = html.get("Head", {})
        for link in [*html.get("Links", []), *head.get("Link", []), *head.get("Scripts", [])]:
            forms.append(query(link.get("url") or ""))
    write("wat.bin", forms)


def index(_pool):
    """Keeps the queries of the URLs that the Common Crawl index file lists, a line for each: its key, a time and a JSON object."""
    forms = []
    for block in members(INDEX, INDEX_BYTES, INDEX_SHA256):
        for line in block.splitlines():
            if b"?" in line:
                forms.append(query(json.loads(line.split(b" ", 2)[2])["url"]))
    write("index.bin", forms)


PARTS = {"fuzz": fuzz, "waf": waf, "attacks": attacks, "wat": wat, "index": index}

if __name__ == "__main__":
    FORMS.mkdir(exist_ok=True)
    with concurrent.futures.ThreadPoolExecutor(8) as workers:
        for part in sys.argv[1:] or PARTS:
            PARTS[part](workers)
