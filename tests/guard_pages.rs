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

    /// `input` copied against `edge` of the readable page.
    fn place(&mut self, input: &[u8], edge: Edge) -> &[u8] {
        assert!(input.len() <= self.page);
        let offset = match edge {
            Edge::End => 2 * self.page - input.len(),
            Edge::Start => self.page,
        };
        #[expect(unsafe_code, reason = "writes the input into the readable page and borrows it from there")]
        // SAFETY: `offset..offset + input.len()` lies in the readable and writable middle page, which lives as long as
        // `self`, and the returned slice borrows `self` mutably, so no other write overlaps it.
        unsafe {
            let start = self.base.add(offset);
            ptr::copy_nonoverlapping(input.as_ptr(), start, input.len());
            slice::from_raw_parts(start, input.len())
        }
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
    if let Ok(text) = str::from_utf8(bytes) {
        seen.push(whatwg::COMPONENT.encode(text).collect::<String>());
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
