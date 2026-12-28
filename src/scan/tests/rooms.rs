//! Every kernel with input and room that end at a page that can neither be read nor written, so that a load or a store
//! past either faults. Under Miri, which knows the bounds of every allocation, and where there are no such pages, each
//! is an allocation of its very size.

#[cfg(feature = "alloc")]
use crate::scan::{
    backends::{decodes, into_slices},
    decode_into,
    decode_onto,
    encode_onto,
    mode::{Form, Lenient},
};
use crate::{
    HexCase,
    rfc3986,
    scan::{
        Escapes,
        HighBytes,
        Room,
        SHORT,
        ScanClass,
        backends::encodes,
        encode_whole,
        room::SLACK,
        scalar,
        tests::{Numbers, escaped},
    },
};
#[cfg(all(unix, not(miri)))]
use core::{ptr, slice};
use std::vec::Vec;

/// A page that can be written, before one that cannot be touched.
#[cfg(all(unix, not(miri)))]
struct Edge {
    /// The start of both.
    base: *mut u8,
    /// The size of one.
    page: usize,
}

#[cfg(all(unix, not(miri)))]
impl Edge {
    /// Maps the two pages.
    fn new() -> Edge {
        #[expect(unsafe_code, reason = "reads the page size")]
        // SAFETY: `sysconf` with a valid name has no preconditions.
        let page = usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap();
        let (access, kind) = (libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANON);
        #[expect(unsafe_code, reason = "maps two pages")]
        // SAFETY: a private and anonymous mapping, for which the system picks the place.
        let base = unsafe { libc::mmap(ptr::null_mut(), 2 * page, access, kind, -1, 0) };
        assert_ne!(base, libc::MAP_FAILED);
        let base = base.cast::<u8>();
        #[expect(unsafe_code, reason = "protects the second page")]
        // SAFETY: the second page belongs to the mapping, and nothing borrows it.
        let protected = unsafe { libc::mprotect(base.wrapping_add(page).cast(), page, libc::PROT_NONE) };
        assert_eq!(protected, 0);
        Edge { base, page }
    }

    /// What `check` says of the last `len` bytes before the edge.
    fn with<R>(&mut self, len: usize, check: impl FnOnce(&mut [u8]) -> R) -> R {
        assert!(len <= self.page);
        #[expect(unsafe_code, reason = "borrows bytes of the page that can be written")]
        // SAFETY: the bytes lie in the first page, which the mapping has set to zero and which lives as long as `self`,
        // and `self` is borrowed mutably while they are used.
        let bytes = unsafe { slice::from_raw_parts_mut(self.base.add(self.page - len), len) };
        check(bytes)
    }
}

#[cfg(all(unix, not(miri)))]
impl Drop for Edge {
    fn drop(&mut self) {
        #[expect(unsafe_code, reason = "unmaps the pages that this value has mapped")]
        // SAFETY: `new` made the mapping, and nothing borrows it any more.
        unsafe {
            libc::munmap(self.base.cast(), 2 * self.page);
        }
    }
}

/// An allocation, whose end is the edge.
#[cfg(not(all(unix, not(miri))))]
struct Edge(Vec<u8>);

#[cfg(not(all(unix, not(miri))))]
impl Edge {
    /// Without bytes yet.
    const fn new() -> Edge {
        Edge(Vec::new())
    }

    /// What `check` says of the last `len` bytes before the edge, which are all there are.
    fn with<R>(&mut self, len: usize, check: impl FnOnce(&mut [u8]) -> R) -> R {
        self.0 = std::vec![0; len];
        check(&mut self.0)
    }
}

/// Texts of `len` bytes that are escaped whole, not at all, in their first or last bytes alone or in all others, and
/// some without a pattern.
fn texts(len: usize, numbers: &mut Numbers) -> Vec<Vec<u8>> {
    let mut texts = Vec::from([std::vec![b'a'; len], std::vec![b'%'; len], std::vec![b' '; len], std::vec![0xFF; len]]);
    let widths: &[usize] = if cfg!(miri) { &[8] } else { &[1, 8, 9, 24, 31, 32, 33] };
    for &width in widths {
        for (inside, outside) in [(b'/', b'a'), (b'a', b'/')] {
            let edge = len - width.min(len);
            texts.push((0..len).map(|at| if at < width { inside } else { outside }).collect());
            texts.push((0..len).map(|at| if at >= edge { inside } else { outside }).collect());
        }
    }
    texts.extend((0..if cfg!(miri) { 1 } else { 12 }).map(|_| numbers.text(len)));
    texts
}

#[test]
fn an_escaping_keeps_within_its_input_and_its_room() {
    let (mut from, mut to) = (Edge::new(), Edge::new());
    let mut numbers = Numbers(0x9E37_79B9_7F4A_7C15);
    let unreserved = rfc3986::UNRESERVED.scan_class();
    let classes = [unreserved, unreserved.with_high(HighBytes::Pass), ScanClass::new(0, HighBytes::Stop)];
    let lens: Vec<usize> = if cfg!(miri) { Vec::from([33, 97]) } else { (0..=200).collect() };
    for len in lens {
        for (round, src) in texts(len, &mut numbers).into_iter().enumerate() {
            let escapes = Escapes::new(classes[round % 3], HexCase::Upper, round % 2 == 0);
            let expected = escaped(&src, &escapes);
            from.with(len, |input| {
                input.copy_from_slice(&src);
                for (name, encode) in encodes().into_iter().filter(|_| len >= SHORT) {
                    for room in [expected.len() + SLACK, expected.len() + SLACK - 1, expected.len(), 103, 104, 105] {
                        to.with(room, |out| {
                            let (read, wrote) = encode(input, &escapes, &mut Room::of(out));
                            assert_eq!(out.get(..wrote), Some(&escaped(&src[..read], &escapes)[..]), "{name} {room} {src:?}");
                            // A kernel that is told that this much is enough asks no more. The dispatch is never told.
                            assert!(room != expected.len() + SLACK || name == "dispatch" || read == len, "{name} {src:?}");
                        });
                    }
                }
                let run = scalar::find_stop(input, escapes.class());
                to.with(expected.len(), |out| {
                    assert_eq!(encode_whole(input, run, &escapes, &mut Room::of(out)), Some(expected.len()), "{src:?}");
                    assert_eq!(out, &expected[..]);
                });
                #[cfg(feature = "alloc")]
                for capacity in [0, expected.len(), expected.len() + SLACK, 3 * len + SLACK] {
                    let mut out = Vec::with_capacity(capacity);
                    let start = (out.as_ptr(), out.capacity());
                    encode_onto(input, run, &escapes, &mut out);
                    assert_eq!(out, expected);
                    // An output that has room stays where it is.
                    assert!(capacity < expected.len() || start == (out.as_ptr(), out.capacity()), "{capacity} {src:?}");
                }
            });
        }
    }
}

#[cfg(feature = "alloc")]
#[test]
fn a_decoding_keeps_within_its_input_and_its_room() {
    let (mut from, mut to) = (Edge::new(), Edge::new());
    let mut numbers = Numbers(0x2545_F491_4F6C_DD1D);
    for round in 0..if cfg!(miri) { 4 } else { 4000 } {
        let len = if round % 3 == 0 { numbers.below(70) } else { 60 + numbers.below(240) };
        let mut src = Vec::new();
        while src.len() < len {
            let density = [0, 3, 30, 80, 100][numbers.below(5)];
            for _ in 0..=numbers.below(60) {
                match (numbers.below(100) < density, numbers.below(20)) {
                    (true, 0) => src.extend_from_slice([&b"%"[..], b"%4", b"%g1", b"%%"][numbers.below(4)]),
                    (true, digit) => src.extend_from_slice(&[b'%', b"0123456789abcdefABCDEF"[digit], b"7F"[digit % 2]]),
                    (false, _) => src.push(b"abc+4"[numbers.below(5)]),
                }
            }
        }
        from.with(src.len(), |input| {
            input.copy_from_slice(&src);
            /// The output of mode `$mode`, in every room that matters.
            macro_rules! check {
                ($mode:ident) => {
                    let mut expected = Vec::new();
                    assert_eq!(into_slices::<$mode>(&src, |slice| scalar::decode::<$mode>(&src, &mut Room::of(slice)), &mut expected), None);
                    for (name, decode) in decodes::<$mode>() {
                        let mut out = Vec::new();
                        assert_eq!(decode(input, &mut out), None, "{name}");
                        assert_eq!(out, expected, "{name} {src:?}");
                    }
                    for spare in [0, 1, 7, 40] {
                        to.with(expected.len() + spare, |out| {
                            out.fill(0xA5);
                            assert!(matches!(decode_into::<$mode, true>(input, Room::of(out)), Ok(Ok(len)) if len == expected.len()), "{src:?}");
                            let (output, after) = out.split_at(expected.len());
                            assert_eq!(output, expected, "{src:?}");
                            assert!(after.iter().all(|&byte| byte == 0xA5), "a byte past the output was written for {src:?}");
                        });
                    }
                    if let Some(short) = expected.len().checked_sub(1) {
                        to.with(short, |out| assert!(decode_into::<$mode, true>(input, Room::of(out)).is_err(), "{src:?}"));
                    }
                    let mut onto = Vec::new();
                    decode_onto::<$mode>(input, &mut onto);
                    assert_eq!(onto, expected);
                };
            }
            check!(Lenient);
            check!(Form);
        });
    }
}
