//! Every backend this CPU runs against the scalar reference, for every length up to three 64-byte blocks and an
//! interesting byte at every position.

#[cfg(feature = "alloc")]
use crate::scan::{capacity_for, encode_onto, longest_output};
use crate::{
    HexCase,
    hex,
    rfc3986,
    scan::{
        Escapes,
        HighBytes,
        Room,
        SMALL,
        ScanClass,
        backends::{
            count_stop_shorts,
            count_stops,
            decodes,
            encode_all,
            encode_shorts,
            encodes,
            find_stop_shorts,
            find_stops,
            members,
            scalar_decoded,
            scalar_members,
            validates,
        },
        encode_whole,
        mode::Valid,
        room::SLACK,
        room_for,
        scalar,
    },
};
use core::{hint::black_box, ops::Range};
use std::{string::String, vec::Vec};

mod rooms;

/// Lengths to test: every one up to three blocks under Miri's budget, and past it otherwise.
fn lengths() -> Range<usize> {
    if cfg!(miri) { 0..40 } else { 0..200 }
}

/// A run of `len` unreserved bytes with `insert` written at `at`, cut to `len`.
fn with_at(len: usize, at: usize, insert: &[u8]) -> Vec<u8> {
    let mut bytes: Vec<u8> = (0..len).map(|i| b"abcXYZ019-._~"[i % 13]).collect();
    for (k, &byte) in insert.iter().enumerate() {
        if let Some(slot) = bytes.get_mut(at + k) {
            *slot = byte;
        }
    }
    bytes
}

#[test]
fn class_scans_agree_with_the_scalar_scan() {
    let classes = [
        rfc3986::UNRESERVED.scan_class(),
        rfc3986::UNRESERVED.scan_class().with_high(HighBytes::Pass),
        ScanClass::new(u128::MAX, HighBytes::Stop),
        ScanClass::new(0, HighBytes::Pass),
    ];
    for class in &classes {
        for len in lengths() {
            for at in 0..=len {
                for insert in [&b" "[..], b"\xC3", b"%", b"\x7F", b"\x80"] {
                    let hay = with_at(len, at, insert);
                    let expected = scalar::find_stop(&hay, class);
                    for (name, find_stop) in find_stops() {
                        assert_eq!(find_stop(&hay, class), expected, "{name} {class:?} {hay:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn class_scans_agree_on_every_byte_under_any_class() {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let (classes, lens): (usize, &[usize]) = if cfg!(miri) { (2, &[17, 65]) } else { (16, &[17, 33, 65, 130]) };
    for k in 0..classes {
        let high = if k % 2 == 0 { HighBytes::Stop } else { HighBytes::Pass };
        let class = ScanClass::new(u128::from(next()) << 64 | u128::from(next()), high);
        let Some(filler) = (0..=255u8).find(|&byte| class.passes(byte)) else {
            continue;
        };
        for &len in lens {
            for at in [0, 15, 16, 31, 32, 63, len - 1].into_iter().filter(|&at| at < len) {
                for byte in 0..=255u8 {
                    let mut hay = vec![filler; len];
                    hay[at] = byte;
                    let expected = scalar::find_stop(&hay, &class);
                    for (name, find_stop) in find_stops() {
                        assert_eq!(find_stop(&hay, &class), expected, "{name} {class:?} {byte:#x} at {at} of {len}");
                    }
                }
            }
        }
    }
}

#[test]
fn escape_checks_agree_with_the_scalar_check() {
    for len in lengths() {
        for at in 0..=len {
            for insert in [&b"%41"[..], b"%4", b"%", b"%%41", b"%4%", b"%g1", b"%1g", b"%Ff%"] {
                let bytes = with_at(len, at, insert);
                let expected = scalar::validate(&bytes);
                for (name, validate) in validates() {
                    assert_eq!(validate(&bytes), expected, "{name} {:?}", String::from_utf8_lossy(&bytes));
                }
            }
        }
    }
}

#[test]
fn members_and_escapes_are_told_from_all_else_in_one_pass() {
    let mut numbers = Numbers(0x9E6D_62D0_6F6A_02C1);
    let unreserved = rfc3986::UNRESERVED.scan_class();
    // Without its digits, a class passes no digit of an escape.
    let letters = (b'0'..=b'9').fold(unreserved, ScanClass::without);
    for class in [unreserved, unreserved.with_high(HighBytes::Pass), letters] {
        // Under Miri one length for each number of sixteens that a kernel reads, and two of 64 bytes and more.
        let lens: Vec<usize> = if cfg!(miri) {
            Vec::from([3, 15, 32, 47, 63, 64, 67])
        } else {
            lengths().collect()
        };
        let texts = lens.into_iter().flat_map(|len| {
            (0..=len).step_by(if cfg!(miri) { 31 } else { 1 }).flat_map(move |at| {
                [
                    &b"%41"[..],
                    b"%4",
                    b"%",
                    b"%%41",
                    b"%4%",
                    b"%g1",
                    b"%1g",
                    b"%Ff%",
                    b"/",
                    b"\xC3\xA9",
                    b"%41%C3%A9%2F",
                ]
                .map(|insert| with_at(len, at, insert))
            })
        });
        let random = (0..if cfg!(miri) { 5 } else { 3000 }).map(|_| {
            let (len, faulty) = (numbers.below(200), numbers.below(4) == 0);
            let mut text = Vec::new();
            while text.len() < len {
                match numbers.below(3) {
                    0 => text.extend_from_slice(b"%7e"),
                    1 => text.push(b"ab~-"[numbers.below(4)]),
                    _ if faulty && numbers.below(20) == 0 => text.push(b"/%0"[numbers.below(3)]),
                    _ => text.extend_from_slice(b"%00%AF"),
                }
            }
            text
        });
        for text in texts.chain(random) {
            let expected = scalar_members(&text, &class);
            for (name, members) in members() {
                let answer = members(&text, &class);
                assert!(!answer || expected, "{name} {:?}", String::from_utf8_lossy(&text));
                // The dispatch may be to a backend without such a kernel, and fewer than four bytes are left to the
                // caller.
                let unknown = text.len() < 4 || name == "dispatch";
                assert!(answer || !expected || unknown, "{name} {:?}", String::from_utf8_lossy(&text));
            }
        }
    }
}

#[test]
fn decoders_agree_with_the_scalar_decoder() {
    for len in lengths() {
        for at in 0..=len {
            for insert in [&b"%41"[..], b"%C3%A9", b"%25%2541", b"%ff%00%7E"] {
                let mut bytes = with_at(len, at, insert);
                // A cut that leaves part of an escape at the end is not valid input for a decoder.
                while scalar::validate(&bytes).is_err() {
                    bytes.pop();
                }
                let expected = scalar_decoded(&bytes);
                for (name, decode) in decodes::<Valid>() {
                    let mut out = Vec::new();
                    assert_eq!(decode(&bytes, &mut out), None, "{name}");
                    assert_eq!(out, expected, "{name} {:?}", String::from_utf8_lossy(&bytes));
                }
            }
        }
    }
}

#[test]
fn decoders_of_valid_input_do_not_panic_on_input_that_is_not() {
    // Every `%` followed by a `%`: the digits the decoders assume take lanes the length counts as past the input.
    for len in [4, 5, 15, 16, 17, 31, 32, 40, 63, 64, 100] {
        let bytes = vec![b'%'; len];
        for (name, decode) in decodes::<Valid>() {
            let mut out = Vec::new();
            assert_eq!(decode(&bytes, &mut out), None, "{name} {len}");
        }
    }
}

#[test]
fn dense_escapes_decode_across_block_boundaries() {
    let bytes: Vec<u8> = (0..=255u8).flat_map(|byte| hex::encode_byte(byte, HexCase::Lower)).collect();
    for start in 0..3 {
        let slice = &bytes[start * 3..];
        let expected = scalar_decoded(slice);
        assert_eq!(expected.len(), 256 - start);
        for (name, decode) in decodes::<Valid>() {
            let mut out = Vec::new();
            assert_eq!(decode(slice, &mut out), None, "{name}");
            assert_eq!(out, expected, "{name}");
        }
    }
}

#[test]
fn every_pair_of_bytes_after_a_percent_checks_and_decodes_like_the_scalar_scanners() {
    let step = if cfg!(miri) { 37 } else { 1 };
    for hi in (0..=255u8).step_by(step) {
        for lo in (0..=255u8).step_by(step) {
            for prefix in [0, 13, 30, 62] {
                let mut bytes = with_at(prefix + 3 + 20, prefix, &[b'%', hi, lo]);
                bytes.truncate(prefix + 3 + usize::from(hi % 21));
                let expected = scalar::validate(&bytes);
                assert_eq!(expected.is_ok(), hex::decode_pair(hi, lo).is_some(), "{hi:#x} {lo:#x}");
                for (name, validate) in validates() {
                    assert_eq!(validate(&bytes), expected, "{name} {hi:#x} {lo:#x} {prefix}");
                }
                if expected.is_ok() {
                    let decoded = scalar_decoded(&bytes);
                    assert!(decoded.contains(&(hex::decode_pair(hi, lo).unwrap())));
                    for (name, decode) in decodes::<Valid>() {
                        let mut out = Vec::new();
                        assert_eq!(decode(&bytes, &mut out), None, "{name}");
                        assert_eq!(out, decoded, "{name} {hi:#x} {lo:#x} {prefix}");
                    }
                }
            }
        }
    }
}

/// The output of every byte of `src` by `escapes`, a byte at a time.
fn escaped(src: &[u8], escapes: &Escapes) -> Vec<u8> {
    src.iter()
        .flat_map(|&byte| {
            let [first, second, third, len] = escapes.word(byte).to_le_bytes();
            [first, second, third].into_iter().take(usize::from(len))
        })
        .collect()
}

/// Classes that pass or stop the bytes the tests insert, with and without non-ASCII bytes.
fn test_classes() -> [ScanClass; 5] {
    [
        rfc3986::UNRESERVED.scan_class(),
        rfc3986::UNRESERVED.scan_class().with_high(HighBytes::Pass),
        rfc3986::UNRESERVED.add(b'+').remove(b'~').scan_class(),
        ScanClass::new(!(1 << b' ' | 1 << b'+' | 1 << b'%'), HighBytes::Stop),
        ScanClass::new(0, HighBytes::Pass),
    ]
}

#[test]
fn short_class_scans_agree_with_the_scalar_scan() {
    for class in &test_classes() {
        for len in 0..32 {
            for at in 0..=len {
                for insert in [&b" "[..], b"\xC3", b"%", b"\x7F", b"\x80", b"  "] {
                    let hay = with_at(len, at, insert);
                    let expected = scalar::find_stop(&hay, class);
                    for (name, find_stop) in find_stop_shorts() {
                        assert_eq!(find_stop(&hay, class), expected, "{name} {class:?} {hay:?}");
                    }
                }
            }
        }
    }
}

/// On a CPU that is not known to run it, it writes nothing.
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[test]
fn a_scan_that_copies_finds_the_same_stops_and_writes_the_input_alone() {
    use crate::scan::{copy_small, stops_small};
    for class in &test_classes() {
        let (ascii, high) = (class.ascii(), class.high());
        for len in 0..SMALL {
            for at in (0..=len).step_by(if cfg!(miri) { 9 } else { 1 }) {
                for insert in [&b"a"[..], b" ", b"\xC3", b"%", b"\x7F", b"  "] {
                    let src = with_at(len, at, insert);
                    let mut out = [0xA5; SMALL + 8];
                    let mut expected = out;
                    // This scan detects the level of the CPU, which the other only reads.
                    let stops = stops_small(&src, ascii, high);
                    if let Some(shorter) = len.checked_sub(1) {
                        assert_eq!(copy_small(&src, ascii, high, &mut Room::of(&mut out[..shorter])), None);
                        assert_eq!(out, expected, "{class:?} {src:?}");
                    }
                    if let Some(found) = copy_small(&src, ascii, high, &mut Room::of(&mut out[..len])) {
                        assert_eq!(found, stops, "{class:?} {src:?}");
                        expected[..len].copy_from_slice(&src);
                    }
                    assert_eq!(out, expected, "{class:?} {src:?}");
                }
            }
        }
    }
}

#[test]
fn short_counts_of_stops_agree_with_the_scalar_count() {
    for class in &test_classes() {
        for len in 0..32 {
            for at in 0..=len {
                for insert in [&b" "[..], b"\xC3", b"%", b"\x7F", b"\x80", b"  ", b" \xC3\xA9%"] {
                    let hay = with_at(len, at, insert);
                    let expected = scalar::count_stops(&hay, class);
                    for (name, count) in count_stop_shorts() {
                        assert_eq!(count(&hay, class), expected, "{name} {class:?} {hay:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn counts_of_stops_agree_with_the_scalar_count() {
    for class in &test_classes() {
        for len in lengths() {
            for at in 0..=len {
                let hay = with_at(len, at, b" \xC3\xA9%");
                let expected = scalar::count_stops(&hay, class);
                for (name, count) in count_stops() {
                    assert_eq!(count(&hay, class), expected, "{name} {class:?} {hay:?}");
                }
            }
        }
    }
}

/// Numbers below a bound, always the same, for texts that no pattern of lengths and positions covers.
struct Numbers(u64);

impl Numbers {
    /// The next number, below `bound`, which is at most 1024.
    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 20 & 1023).unwrap() % bound
    }

    /// A text of `len` bytes in stretches of up to 200 that need an escape for none to all of their bytes.
    fn text(&mut self, len: usize) -> Vec<u8> {
        let mut text = Vec::new();
        while text.len() < len {
            let density = [0, 1, 4, 12, 40, 100][self.below(6)];
            for _ in 0..=self.below(200) {
                let pool: &[u8] = if self.below(100) < density {
                    b" +%/\xC3\xA9\x00\x7F\xFF"
                } else {
                    b"abcXYZ019-._~"
                };
                text.push(pool[self.below(pool.len())]);
            }
        }
        text.truncate(len);
        text
    }
}

#[test]
fn texts_of_changing_density_escape_like_a_byte_at_a_time() {
    let mut numbers = Numbers(0x9E37_79B9_7F4A_7C15);
    for round in 0..if cfg!(miri) { 3 } else { 3000 } {
        let len = 32 + numbers.below(if cfg!(miri) { 150 } else { 1000 });
        let src = numbers.text(len);
        let class = test_classes()[round % 5];
        let escapes = Escapes::new(class, if round % 2 == 0 { HexCase::Upper } else { HexCase::Lower }, round % 3 == 0);
        let expected = escaped(&src, &escapes);
        assert_eq!(escapes.output_len(&src), expected.len(), "{escapes:?} {src:?}");
        // The least room that any step takes, some more, and room for the whole output and what the stores reach past
        // it.
        for room in [104, 105 + numbers.below(400), expected.len() + SLACK] {
            for (name, encode) in encodes() {
                assert_eq!(encode_all(encode, &src, &escapes, room.max(104)), expected, "{name} {room} {escapes:?} {src:?}");
            }
        }
    }
}

#[test]
fn whole_outputs_fill_a_slice_of_their_length_and_no_shorter_one() {
    let mut numbers = Numbers(0x2545_F491_4F6C_DD1D);
    for round in 0..if cfg!(miri) { 3 } else { 3000 } {
        // Every other text is one that the short kernels take.
        let len = numbers.below(if round % 2 == 0 { SMALL } else { 400 });
        let src = numbers.text(len);
        let class = test_classes()[round % 5];
        let escapes = Escapes::new(class, HexCase::Upper, round % 3 == 0);
        let expected = escaped(&src, &escapes);
        let run = scalar::find_stop(&src, escapes.class());
        for spare in [0, 1, 23, 200] {
            // The bytes after the slice stay as they are.
            let mut out = std::vec![0xA5; expected.len() + spare + 8];
            let (slice, after) = out.split_at_mut(expected.len() + spare);
            assert_eq!(
                encode_whole(&src, run, &escapes, &mut Room::of(slice)),
                Some(expected.len()),
                "{escapes:?} {src:?}"
            );
            assert_eq!(slice.get(..expected.len()), Some(&expected[..]), "{escapes:?} {src:?}");
            assert_eq!(after, [0xA5; 8]);
        }
        if let Some(short) = expected.len().checked_sub(1 + numbers.below(3)) {
            let mut out = std::vec![0; short];
            assert_eq!(encode_whole(&src, run, &escapes, &mut Room::of(&mut out)), None, "{escapes:?} {src:?}");
        }
        #[cfg(feature = "alloc")]
        for capacity in [0, 6, 6 + expected.len(), 6 + 3 * len + SLACK] {
            let mut out = Vec::with_capacity(capacity);
            if capacity > 0 {
                out.extend_from_slice(b"before");
            }
            let before = out.len();
            encode_onto(&src, run, &escapes, &mut out);
            assert_eq!(out.get(before..), Some(&expected[..]), "{capacity} {escapes:?} {src:?}");
        }
    }
}

/// Leaves `byte` all over the stack that the next call takes.
#[inline(never)]
fn paint(byte: u8) {
    black_box([byte; 4096]);
}

#[test]
fn nothing_of_the_stack_gets_into_a_slice() {
    let encoder = rfc3986::UNRESERVED.encoder();
    // Every length of the short kernels and some past them, with an escape in every `step` bytes.
    for len in (1..=70).step_by(if cfg!(miri) { 3 } else { 1 }) {
        for step in [2, 7, 64] {
            let text: String = (0..len).map(|at| if at % step == 1 { '/' } else { 'a' }).collect();
            // The bytes past the output may change, but not to what the stack held. Miri also refuses a byte that is
            // not initialised.
            let [first, second] = [0x5A, 0xA5].map(|byte| {
                paint(byte);
                let mut out = [0u8; 256];
                assert!(encoder.encode_to_slice(&text, &mut out).is_ok(), "{text:?}");
                out
            });
            assert_eq!(first, second, "{text:?}");
        }
    }
}

#[cfg(feature = "alloc")]
#[test]
fn no_length_starts_again_at_zero() {
    // An input that a 32-bit address space holds and whose output it does not.
    let longest = longest_output(usize::MAX / 2);
    assert_eq!(longest, usize::MAX);
    assert_eq!(capacity_for(0, longest), usize::MAX);
    // Sums that pass the end by the copied bytes, or by the slack alone.
    assert_eq!(capacity_for(100, usize::MAX - 50), usize::MAX);
    assert_eq!(capacity_for(0, usize::MAX - SLACK + 1), usize::MAX);
    assert_eq!(capacity_for(7, 30), 37 + SLACK);
}

#[test]
fn escaping_kernels_agree_with_the_byte_at_a_time_output() {
    let rooms: &[usize] = if cfg!(miri) { &[104] } else { &[104, 512] };
    for class in test_classes() {
        for case in [HexCase::Upper, HexCase::Lower] {
            for plus in [false, true] {
                let escapes = Escapes::new(class, case, plus);
                for len in lengths().step_by(3) {
                    for at in (0..=len).step_by(if cfg!(miri) { 7 } else { 5 }) {
                        for insert in [&b" +"[..], b"\xC3\xA9 \xFF", &[b' '; 40]] {
                            let src = with_at(len, at, insert);
                            let expected = escaped(&src, &escapes);
                            for (name, encode) in encodes() {
                                for &room in rooms {
                                    let out = encode_all(encode, &src, &escapes, room);
                                    assert_eq!(out, expected, "{name} {room} {class:?} {case:?} {plus} {src:?}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn short_escaping_agrees_with_the_byte_at_a_time_output_for_every_byte_in_every_lane() {
    for class in test_classes() {
        for case in [HexCase::Upper, HexCase::Lower] {
            for plus in [false, true] {
                let escapes = Escapes::new(class, case, plus);
                for len in (0..SMALL).step_by(if cfg!(miri) { 9 } else { 1 }) {
                    // Every byte in every lane of the first vector, fewer past it, where the lanes repeat the same code.
                    let bytes = if cfg!(miri) {
                        61
                    } else if len < 16 {
                        3
                    } else {
                        17
                    };
                    for byte in (0..=255u8).step_by(bytes) {
                        for at in (0..len.max(1)).step_by(if cfg!(miri) { 5 } else { 1 }) {
                            let src = with_at(len, at, &[byte, b' ', b'+']);
                            let expected = escaped(&src, &escapes);
                            for (name, encode_short) in encode_shorts() {
                                let mut out = [0u8; room_for(4)];
                                match encode_short(&src, &escapes, &mut out) {
                                    None => assert_eq!(expected, src, "{name} {class:?} {plus} {src:?}"),
                                    Some(written) => {
                                        assert_ne!(expected, src, "{name} {class:?} {plus} {src:?}");
                                        assert_eq!(out.get(..written), Some(&expected[..]), "{name} {class:?} {case:?} {plus} {src:?}");
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn escaping_kernels_spell_every_byte_in_every_lane() {
    let class = rfc3986::UNRESERVED.scan_class();
    for case in [HexCase::Upper, HexCase::Lower] {
        for plus in [false, true] {
            let escapes = Escapes::new(class, case, plus);
            for len in [32, 47, 79] {
                for byte in (0..=255u8).step_by(if cfg!(miri) { 31 } else { 1 }) {
                    for at in 0..len {
                        let src = with_at(len, at, &[byte]);
                        let expected = escaped(&src, &escapes);
                        for (name, encode) in encodes() {
                            assert_eq!(encode_all(encode, &src, &escapes, 104), expected, "{name} {byte:#x} at {at} of {len}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn searches_agree_with_a_byte_at_a_time_search() {
    let lens: Vec<usize> = if cfg!(miri) { vec![0, 3, 5, 9, 15, 17, 70] } else { (0..300).collect() };
    for len in lens {
        for at in (0..=len).step_by(if cfg!(miri) { 4 } else { 1 }) {
            for needle in *b"%+\0\x80\xFF" {
                // The needle alone, and after the bytes one above and one below it, which the word search must not
                // take for it.
                for insert in [&[needle][..], &[needle.wrapping_add(1), needle.wrapping_sub(1), needle]] {
                    let hay = with_at(len, at, insert);
                    let expected = hay.iter().position(|&byte| byte == needle);
                    assert_eq!(scalar::find_byte(&hay, needle), expected, "{len} {at} {needle:#x}");
                    if needle == b'%' {
                        assert_eq!(scalar::find_percent(&hay), expected, "{len} {at}");
                    }
                }
            }
        }
    }
}

/// The splitter of a form, which the form module has with `alloc`.
#[cfg(feature = "alloc")]
mod splitting {
    use crate::scan::backends::check_split;
    use std::vec::Vec;

    /// The bytes that a splitter tells apart, and of those it does not a letter and a hex digit: the marks, the two
    /// escapes, and two bytes that are not ASCII, the lowest of them among these.
    const ALPHABET: &[u8; 8] = b"&=%+a2\xC3\x80";

    #[test]
    fn every_short_form_splits_as_the_reference_splits_it() {
        let longest: u32 = if cfg!(miri) { 3 } else { 6 };
        let mut forms = 0;
        for len in 0..=longest {
            let mut digits = vec![0_usize; len as usize];
            loop {
                let form: Vec<u8> = digits.iter().map(|&digit| ALPHABET[digit]).collect();
                check_split(&form);
                forms += 1;
                // The next string of this length, counted in the base of the alphabet.
                let Some(turned) = digits.iter().position(|&digit| digit + 1 < ALPHABET.len()) else {
                    break;
                };
                digits[turned] += 1;
                digits[..turned].fill(0);
            }
        }
        assert_eq!(forms, (0..=longest).map(|len| ALPHABET.len().pow(len)).sum::<usize>());
    }

    /// A sequence of `len` bytes whose name has `name` of them, with `mark` written at `at`, where that lies in it.
    fn sequence(len: usize, name: usize, at: usize, mark: u8) -> Vec<u8> {
        let mut sequence: Vec<u8> = (0..len).map(|i| b"abcXYZ019-._~"[i % 13]).collect();
        if let Some(byte) = sequence.get_mut(name) {
            *byte = b'=';
        }
        if let Some(byte) = sequence.get_mut(at) {
            *byte = mark;
        }
        sequence
    }

    #[test]
    fn sequences_of_every_length_split_at_every_place_in_a_window() {
        // Miri runs the splitter that is the reference, so a few forms of each kind are enough there.
        let lens: &[usize] = if cfg!(miri) {
            &[0, 5, 64, 65]
        } else {
            &[
                0, 1, 2, 3, 4, 7, 8, 9, 15, 16, 17, 31, 32, 33, 47, 48, 49, 62, 63, 64, 65, 66, 100, 130, 200, 400,
            ]
        };
        let before: &[usize] = if cfg!(miri) { &[60] } else { &[0, 1, 13, 30, 47, 60, 62, 63, 64, 70] };
        let step = if cfg!(miri) { 3 } else { 1 };
        for &len in lens {
            for name in [0, 1, len / 2, len.saturating_sub(1), len, 63, 64, 65].into_iter().step_by(step) {
                // A mark in the name, on the `=`, in the value and at both ends, and a sequence without one.
                let places = [0, name.saturating_sub(1), name, name + 1, len.saturating_sub(1), len, 63, 64];
                for at in places.into_iter().step_by(step) {
                    for mark in b"%+=a\xC3\x80\xFF".iter().copied().step_by(step) {
                        let this = sequence(len, name, at, mark);
                        for &before in before {
                            // The sequence after one of `before` bytes, at the end of the form and before another.
                            let mut form = sequence(before, 3, before, b'a');
                            form.push(b'&');
                            form.extend_from_slice(&this);
                            check_split(&form);
                            form.extend_from_slice(b"&k=v%20+&&last");
                            check_split(&form);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn forms_of_many_short_sequences_split_across_windows() {
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut below = move |bound: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            usize::try_from(state % 1024).unwrap() % bound
        };
        for _ in 0..if cfg!(miri) { 20 } else { 20_000 } {
            let mut form = Vec::new();
            for _ in 0..below(40) {
                // Mostly letters, so that sequences run to some length, and now and then a long one.
                let len = if below(16) == 0 { below(150) } else { below(24) };
                form.extend((0..len).map(|_| if below(4) == 0 { ALPHABET[below(ALPHABET.len())] } else { b'a' }));
                form.push(b'&');
            }
            check_split(&form);
        }
    }
}

/// The one-pass modes, against the oracle, which needs `alloc`.
#[cfg(feature = "alloc")]
mod modes {
    use super::{Numbers, lengths, with_at};
    use crate::{
        HexCase,
        hex,
        oracle,
        scan::{
            backends::{decodes, scalar_decoded, validates},
            decode_onto,
            mode::{Checked, Form, Lenient, Valid},
            scalar,
        },
    };
    use std::{format, string::String, vec::Vec};

    /// Checks every decoder of every mode on `bytes`: the strict fault of the scalar check or the scalar decoding, the
    /// lenient output of the oracle, and that of a form field, whose `+` becomes a space.
    fn check_modes(bytes: &[u8], label: &str) {
        let valid = scalar::validate(bytes);
        let strict = if valid.is_ok() { scalar_decoded(bytes) } else { Vec::new() };
        for (name, decode) in decodes::<Checked>() {
            let mut out = Vec::new();
            let fault = decode(bytes, &mut out);
            assert_eq!(fault, valid.err(), "checked {name} {label} {:?}", String::from_utf8_lossy(bytes));
            if fault.is_none() {
                assert_eq!(out, strict, "checked {name} {label} {:?}", String::from_utf8_lossy(bytes));
            }
        }
        let lenient = oracle::decode_lenient(bytes);
        for (name, decode) in decodes::<Lenient>() {
            let mut out = Vec::new();
            assert_eq!(decode(bytes, &mut out), None, "lenient {name}");
            assert_eq!(out, lenient, "lenient {name} {label} {:?}", String::from_utf8_lossy(bytes));
        }
        let mut onto = b"before".to_vec();
        decode_onto::<Lenient>(bytes, &mut onto);
        assert_eq!(
            onto.strip_prefix(b"before"),
            Some(&lenient[..]),
            "lenient onto {label} {:?}",
            String::from_utf8_lossy(bytes)
        );
        let spaced: Vec<u8> = bytes.iter().map(|&byte| if byte == b'+' { b' ' } else { byte }).collect();
        let field = oracle::decode_lenient(&spaced);
        for (name, decode) in decodes::<Form>() {
            let mut out = Vec::new();
            assert_eq!(decode(bytes, &mut out), None, "form {name}");
            assert_eq!(out, field, "form {name} {label} {:?}", String::from_utf8_lossy(bytes));
        }
    }

    #[test]
    fn no_length_starts_a_load_outside_of_the_text() {
        // The allocation ends with the text, so Miri refuses a load that leaves it on either side. It gets each length
        // with a `%` at the start and without one, the two answers of a look at the text.
        for len in 0..=if cfg!(miri) { 17 } else { 33 } {
            for at in (0..=len).step_by(if cfg!(miri) { len.max(1) } else { 1 }) {
                let mut text = std::vec![b'a'; len].into_boxed_slice();
                if let Some(byte) = text.get_mut(at) {
                    *byte = b'%';
                }
                for (name, validate) in validates() {
                    assert_eq!(validate(&text), scalar::validate(&text), "{name} {len} bytes with a `%` at {at}");
                }
                check_modes(&text, "one `%`");
            }
        }
    }

    /// The inserts of the mode tests. Under Miri, those that reach every rule: a cut escape, a `%` before an escape,
    /// `+`, and a character.
    fn inserts() -> &'static [&'static [u8]] {
        if cfg!(miri) {
            &[b"%4", b"%%41", b"+%2B+", b"%C3%A9+"]
        } else {
            &[
                b"%41",
                b"%4",
                b"%",
                b"%%41",
                b"%4%",
                b"%g1",
                b"%1g",
                b"%Ff%",
                b"+%2B+",
                b"%C3%A9+",
                b"%25%2541",
                b"%%%",
            ]
        }
    }

    /// Every fifth position under Miri, whose budget the valid-mode tests above already take most of.
    fn step() -> usize {
        if cfg!(miri) { 5 } else { 1 }
    }

    #[test]
    fn every_mode_decodes_like_its_reference_at_every_length_and_position() {
        for len in lengths() {
            for at in (0..=len).step_by(step()) {
                for insert in inserts() {
                    check_modes(&with_at(len, at, insert), "");
                }
            }
        }
    }

    #[test]
    fn every_mode_decodes_two_inserts_apart_like_its_reference() {
        // The lengths of two to four vectors, whose escapes then lie in different ones or across two.
        for len in (17..80).step_by(if cfg!(miri) { 13 } else { 1 }) {
            for at in (0..len).step_by(step()) {
                for (k, insert) in inserts().iter().enumerate() {
                    let mut bytes = with_at(len, at, insert);
                    let other = inserts().get((k + 5) % inserts().len()).copied().unwrap_or_default();
                    let far = (at + 17) % len;
                    for (i, &byte) in other.iter().enumerate() {
                        if let Some(slot) = bytes.get_mut(far + i) {
                            *slot = byte;
                        }
                    }
                    check_modes(&bytes, "two");
                }
            }
        }
    }

    /// About 1.1 KiB that decodes to over 600 bytes: the escape of every octet in both cases, with a `+` and plain
    /// runs of up to 70 bytes between them, so that escapes and runs longer than a block cross block boundaries.
    fn long_input() -> Vec<u8> {
        let mut bytes = Vec::new();
        for octet in 0..=255u8 {
            let case = if octet % 2 == 0 { HexCase::Upper } else { HexCase::Lower };
            bytes.extend_from_slice(&hex::encode_byte(octet, case));
            if octet % 7 == 0 {
                bytes.extend_from_slice(b"+ab");
            }
            if octet % 29 == 0 {
                bytes.extend((0..usize::from(octet % 71)).map(|i| b"xyz.-"[i % 5]));
            }
        }
        bytes
    }

    #[test]
    fn long_input_decodes_across_every_block_in_every_mode() {
        let bytes = long_input();
        assert!(bytes.len() > 1100 && oracle::decode_lenient(&bytes).len() > 600);
        // Every cut of the end, so that the last block holds every length and the last escape is cut at every byte.
        let cuts = if cfg!(miri) { 1 } else { 70 };
        for cut in 0..cuts {
            let bytes = &bytes[..bytes.len() - cut];
            check_modes(bytes, &format!("cut {cut}"));
            if scalar::validate(bytes).is_ok() {
                let expected = scalar_decoded(bytes);
                for (name, decode) in decodes::<Valid>() {
                    let mut out = Vec::new();
                    assert_eq!(decode(bytes, &mut out), None, "{name}");
                    assert_eq!(out, expected, "valid {name} cut {cut}");
                }
            }
        }
    }

    #[test]
    fn a_run_of_escapes_gives_way_to_other_text_and_comes_back() {
        // Miri looks at the pointers of the loop for runs and of the loop around it, which write to the same room.
        let taken = if cfg!(miri) { 1 } else { 3 };
        for escapes in [21, 12, 30].into_iter().take(taken) {
            let run = "%41".repeat(escapes);
            let texts = ["some %43 text that is longer than one step of a kernel, %44", "plain text and %42 more", "x"];
            for between in texts.into_iter().take(taken) {
                for start in ["a", "", "ab%45"].into_iter().take(taken) {
                    check_modes(format!("{start}{run}{between}{run}{between}").as_bytes(), "runs");
                }
            }
        }
    }

    #[test]
    fn long_texts_of_changing_density_decode_in_every_mode() {
        let mut numbers = Numbers(0x9E37_79B9_7F4A_7C15);
        for _ in 0..if cfg!(miri) { 1 } else { 3000 } {
            let mut bytes = Vec::new();
            let len = 64 + numbers.below(if cfg!(miri) { 100 } else { 900 });
            while bytes.len() < len {
                let density = [0, 1, 4, 12, 40, 100][numbers.below(6)];
                for _ in 0..=numbers.below(200) {
                    if numbers.below(100) < density {
                        let octet = u8::try_from(numbers.below(256)).unwrap();
                        bytes.extend_from_slice(&hex::encode_byte(octet, HexCase::Upper));
                    } else {
                        bytes.push(b"abcXYZ019-._~+"[numbers.below(14)]);
                    }
                }
            }
            bytes.truncate(len);
            check_modes(&bytes, "cut");
            // Whole escapes again, for the strict decoding, and then one that is none.
            while scalar::validate(&bytes).is_err() {
                bytes.pop();
            }
            bytes.extend_from_slice(b"zzz");
            check_modes(&bytes, "whole");
            let at = numbers.below(bytes.len());
            if let Some(byte) = bytes.get_mut(at) {
                *byte = b'%';
            }
            check_modes(&bytes, "faulty");
        }
    }

    #[test]
    fn a_fault_in_any_block_is_found_at_its_position() {
        let bytes = long_input();
        // A `%` that starts no escape at every position, those at the end of a block and across two among them.
        let step = if cfg!(miri) { 397 } else { 1 };
        for at in (0..bytes.len()).step_by(step) {
            for fault in [&b"%"[..], b"%g", b"%%"] {
                let mut faulty = bytes.clone();
                faulty.splice(at..at, fault.iter().copied());
                check_modes(&faulty, &format!("fault at {at}"));
            }
        }
    }

    #[test]
    fn every_mode_reads_every_pair_of_bytes_after_a_percent() {
        let step = if cfg!(miri) { 73 } else { 1 };
        for hi in (0..=255u8).step_by(step) {
            for lo in (0..=255u8).step_by(step) {
                for prefix in [0, 13, 30, 62] {
                    let mut bytes = with_at(prefix + 3 + 20, prefix, &[b'%', hi, lo]);
                    bytes.truncate(prefix + 3 + usize::from(hi % 21));
                    check_modes(&bytes, &format!("{hi:#x} {lo:#x} {prefix}"));
                }
            }
        }
    }
}
