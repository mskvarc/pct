//! Every scanner on inputs that end at, or start at, a page that cannot be read, so that a vector load past either
//! end of its slice faults instead of reading what happens to be there.
#![cfg(unix)]

use pct::{Pct, form, rfc3986, whatwg};
use std::{ptr, slice, str};

/// Which end of the readable page an input touches.
#[derive(Clone, Copy, Debug)]
enum Edge {
    /// The input ends where the unreadable page after it starts.
    End,
    /// The input starts where the unreadable page before it ends.
    Start,
}

/// Three pages, the first and the last unreadable, with the middle one to write inputs into.
struct GuardedPage {
    /// The start of the mapping.
    base: *mut u8,
    /// The size of one page.
    page: usize,
}

impl GuardedPage {
    /// Maps the three pages and protects the outer two.
    fn new() -> GuardedPage {
        let page = usize::try_from(page_size()).unwrap();
        #[expect(unsafe_code, reason = "maps and protects pages to catch vector loads out of bounds")]
        // SAFETY: an anonymous private mapping of three pages, of which only the first and last change protection.
        let base = unsafe {
            let base = libc::mmap(
                ptr::null_mut(),
                3 * page,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANON,
                -1,
                0,
            );
            assert_ne!(base, libc::MAP_FAILED);
            assert_eq!(libc::mprotect(base, page, libc::PROT_NONE), 0);
            assert_eq!(libc::mprotect(base.cast::<u8>().add(2 * page).cast(), page, libc::PROT_NONE), 0);
            base.cast::<u8>()
        };
        GuardedPage { base, page }
    }

    /// `len` bytes against `edge` of the readable page.
    fn room(&mut self, len: usize, edge: Edge) -> &mut [u8] {
        assert!(len <= self.page);
        let offset = match edge {
            Edge::End => 2 * self.page - len,
            Edge::Start => self.page,
        };
        #[expect(unsafe_code, reason = "borrows bytes of the page that can be read and written")]
        // SAFETY: `offset..offset + len` lies in the readable and writable middle page, which the mapping has set to
        // zero and which lives as long as `self`, and the returned slice borrows `self` mutably, so no other access
        // overlaps it.
        unsafe {
            slice::from_raw_parts_mut(self.base.add(offset), len)
        }
    }

    /// `input` copied against `edge` of the readable page.
    fn place(&mut self, input: &[u8], edge: Edge) -> &[u8] {
        let room = self.room(input.len(), edge);
        room.copy_from_slice(input);
        room
    }
}

impl Drop for GuardedPage {
    fn drop(&mut self) {
        #[expect(unsafe_code, reason = "unmaps the pages this value mapped")]
        // SAFETY: the mapping of three pages at `base` was made by `new` and nothing borrows it any more.
        unsafe {
            libc::munmap(self.base.cast(), 3 * self.page);
        }
    }
}

/// The size of a page.
fn page_size() -> libc::c_long {
    #[expect(unsafe_code, reason = "reads the page size")]
    // SAFETY: `sysconf` with a valid name has no preconditions.
    unsafe {
        libc::sysconf(libc::_SC_PAGESIZE)
    }
}

/// What every scanner of the crate makes of `bytes`, each result written with `Debug`: the byte iterators, the one-pass
/// decoders of every mode, the encoders, validation, decoding and normalization.
fn scan_everything(bytes: &[u8]) -> Vec<String> {
    let mut seen = vec![
        format!("{:?}", pct::decode_lenient(bytes).collect::<Vec<u8>>()),
        format!("{:?}", pct::decode_lenient(bytes).into_bytes()),
        format!(
            "{:?}",
            form::parse(bytes).map(|(name, value)| (name.decode(), value.decode())).collect::<Vec<_>>()
        ),
        format!("{:?}", form::Field::new(bytes).decode()),
        format!("{:?}", pct::decode(bytes).map_err(|error| error.index())),
    ];
    let mut out = b"before".to_vec();
    pct::decode_lenient(bytes).decode_into(&mut out);
    seen.push(format!("{out:?}"));
    if let Ok(text) = str::from_utf8(bytes) {
        let encoded = whatwg::COMPONENT.encode(text);
        let mut out = String::from("before");
        encoded.encode_into(&mut out);
        seen.push(format!("{} {} {out}", encoded.encoded_len(), encoded.to_string()));
        seen.push(encoded.collect::<String>());
        seen.push(rfc3986::UNRESERVED.encoder().encode_bytes(bytes).collect::<String>());
        seen.push(format!("{:?}", Pct::new_in(text, &rfc3986::PATH).map_err(|error| error.index())));
        if let Ok(pct) = Pct::new(text) {
            seen.push(format!("{:?} {:?}", pct.decode(), pct.normalize()));
        }
    }
    seen
}

#[test]
fn no_scanner_reads_past_either_end_of_its_input() {
    let mut page = GuardedPage::new();
    let patterns: [&[u8]; 8] = [b"a", b"%41", b"%", b" ", b"\xC3\xA9", b"%e", b"+", b"%41%4"];
    for len in 0..=300 {
        for pattern in patterns {
            let input: Vec<u8> = pattern.iter().copied().cycle().take(len).collect();
            // The same scanners on a normal allocation, whose neighbouring bytes are readable.
            let expected = scan_everything(&input);
            for edge in [Edge::End, Edge::Start] {
                let placed = page.place(&input, edge);
                assert_eq!(scan_everything(placed), expected, "{len} {pattern:?} {edge:?}");
            }
        }
    }
}

/// Texts of `len` bytes that need an escape for none, for all, or for some of their bytes, in turns or in stretches.
fn texts(len: usize) -> [String; 5] {
    let stretches = "plain text that needs few escapes / and then \u{1}\u{2}\u{3}\u{4}\u{5}\u{6}\u{7}\u{8}\u{b}\u{c}\u{e}\u{f}".repeat(3);
    ["a", " ", "a ", "abcdefg+", &stretches].map(|pattern| pattern.chars().cycle().take(len).collect())
}

#[test]
fn no_kernel_writes_past_either_end_of_a_slice() {
    let (mut source, mut target) = (GuardedPage::new(), GuardedPage::new());
    for len in 0..=300 {
        for text in texts(len) {
            let expected = whatwg::COMPONENT.encode(&text).collect::<String>();
            let encoded = Pct::new(&expected).unwrap();
            for edge in [Edge::End, Edge::Start] {
                let input = str::from_utf8(source.place(text.as_bytes(), edge)).unwrap();
                // Exact room, room to spare, and a byte too few.
                for room in [expected.len(), expected.len() + 7, expected.len().saturating_sub(1)] {
                    let out = target.room(room, edge);
                    let written = whatwg::COMPONENT.encode(input).encode_to_slice(out).ok();
                    assert_eq!(written, (room >= expected.len()).then_some(expected.len()), "{text:?}");
                    if room >= expected.len() {
                        assert_eq!(target.room(room, edge).get(..expected.len()), Some(expected.as_bytes()), "{text:?}");
                    }
                }
                for room in [text.len(), text.len() + 7, text.len().saturating_sub(1)] {
                    let decoded = encoded.decode_to_slice(target.room(room, edge)).ok();
                    assert_eq!(decoded, (room >= text.len()).then_some(text.len()), "{text:?}");
                    if room >= text.len() {
                        assert_eq!(target.room(room, edge).get(..text.len()), Some(text.as_bytes()), "{text:?}");
                    }
                }
            }
        }
    }
}
