//! The splitter of a form for the vector backends: the marks of up to 64 bytes, found once and kept.
//!
//! One pass over a window compares every byte with the bytes that matter and keeps four masks: of the `&`, of the `=`,
//! of the escapes, and of the bytes that keep a field from being text as it is written, which are the escapes and
//! whatever is not ASCII. A sequence ends at the lowest bit of the first mask, its name ends at the lowest bit of the
//! second, and the other two say whether either part has anything to decode or to check. Pairs are short, so one
//! window mostly serves several of them.
//!
//! The masks start at the sequence that is read next, so they move down as sequences are taken, and the end of the
//! input is marked as a `&` is. The first mask alone then says what to do: its lowest bit ends the next sequence, and
//! when it is empty the window is read afresh from where the form stands, which reads the start of a sequence that
//! the last window cut a second time. A whole window without a `&` is the start of a longer sequence, which ends by
//! the search of the bytes after it, the right tool for a long value.
#![expect(clippy::inline_always, reason = "the kernel must inline into the function compiled with each vector feature")]

use crate::scan::{
    scalar,
    simd::{
        backend,
        load::two_words,
        vector::{Vector, Words},
    },
    split::{Known, Sequence},
};

/// The bytes that the masks of one window cover: a bit of a mask each.
const WINDOW: usize = 64;

/// What is known of the start of the input that a form has not read: four masks with one bit per byte, bit 0 for the
/// first byte. Past what they cover every bit is clear, and they cover the input up to the highest bit of the first
/// mask, so none of them needs a length beside it.
#[derive(Clone, Copy, Default)]
pub(crate) struct Splitter {
    /// The `&` bytes, and the end of the input where the masks reach it.
    ampersands: u64,
    /// The `=` bytes.
    equals: u64,
    /// The `%` and `+` bytes.
    escapes: u64,
    /// The `%` and `+` bytes and the bytes that are not ASCII.
    not_text: u64,
}

impl Splitter {
    /// A splitter that knows nothing yet.
    pub(crate) const fn new() -> Splitter {
        Splitter {
            ampersands: 0,
            equals: 0,
            escapes: 0,
            not_text: 0,
        }
    }

    /// Adds the marks of sixteen lanes, as the four masks that [`Vector::masks`] packs into `packed`: of each mask,
    /// the lanes of `keep` counted from lane `skip` go to the bits from `at` on.
    #[inline(always)]
    const fn put(&mut self, packed: u64, skip: usize, keep: u64, at: usize) {
        self.ampersands |= (packed >> skip & keep) << at;
        self.equals |= (packed >> (16 + skip) & keep) << at;
        self.escapes |= (packed >> (32 + skip) & keep) << at;
        self.not_text |= (packed >> (48 + skip) & keep) << at;
    }
}

/// What is known of bytes without a `%` or a `+` where `plain` says so, and without those and anything but ASCII
/// where `text` says so.
#[inline]
const fn known(plain: bool, text: bool) -> Known {
    match (plain, text) {
        (true, true) => Known::Text,
        (true, false) => Known::Octets,
        (false, _) => Known::Nothing,
    }
}

/// The bits below bit `n`: all 64 from `n` of 64 on.
#[inline]
const fn below(n: usize) -> u64 {
    if n < 64 { (1 << n) - 1 } else { u64::MAX }
}

/// `0xFF` in the lanes of `v` that hold each kind of mark: a `&`, a `=`, a `%` or a `+`, and one of those two or a
/// byte that is not ASCII. The needles hold `&`, `=`, `%`, `+` and `0x80` in every lane.
#[inline(always)]
fn kinds<V: Vector>(v: V, [ampersand, equals, percent, plus, top]: [V; 5]) -> [V; 4] {
    let escapes = v.eq(percent).or(v.eq(plus));
    [v.eq(ampersand), v.eq(equals), escapes, escapes.or(v.and(top).eq(top))]
}

/// The marks of the first [`WINDOW`] bytes of `rest`, or of all of it when it is shorter, and then its end marked as
/// a `&` is.
///
/// A whole window is four vectors and one mask of all four for each kind of mark. A shorter one takes its whole
/// vectors one by one, and its end from the last sixteen bytes, which overlap them, or below sixteen bytes from two
/// words that overlap, so that no length costs a loop over bytes and no byte past the end is read. Fewer than four
/// bytes are read one by one.
#[inline(always)]
pub(super) fn window<V: Words>(token: V, rest: &[u8]) -> Splitter {
    let bytes = rest.get(..WINDOW).unwrap_or(rest);
    let len = bytes.len();
    let needles = [b'&', b'=', b'%', b'+', 0x80].map(|needle| token.splat(needle));
    let (chunks, tail) = bytes.as_chunks::<16>();
    if let [a, b, c, d] = chunks {
        let [ampersands_a, equals_a, escapes_a, not_text_a] = kinds(token.load(a), needles);
        let [ampersands_b, equals_b, escapes_b, not_text_b] = kinds(token.load(b), needles);
        let [ampersands_c, equals_c, escapes_c, not_text_c] = kinds(token.load(c), needles);
        let [ampersands_d, equals_d, escapes_d, not_text_d] = kinds(token.load(d), needles);
        return Splitter {
            ampersands: V::masks([ampersands_a, ampersands_b, ampersands_c, ampersands_d]),
            equals: V::masks([equals_a, equals_b, equals_c, equals_d]),
            escapes: V::masks([escapes_a, escapes_b, escapes_c, escapes_d]),
            not_text: V::masks([not_text_a, not_text_b, not_text_c, not_text_d]),
        };
    }
    // Fewer than 64 bytes are the whole input, whose end takes the bit after them.
    let mut marks = Splitter {
        ampersands: 1 << len,
        ..Splitter::new()
    };
    for (n, chunk) in chunks.iter().enumerate() {
        marks.put(V::masks(kinds(token.load(chunk), needles)), 0, 0xFFFF, 16 * n);
    }
    if tail.is_empty() {
        // Whole vectors alone.
    } else if let Some(last) = bytes.last_chunk::<16>() {
        // The lanes that the whole vectors have marked already are marked again, to the same bits.
        marks.put(V::masks(kinds(token.load(last), needles)), 0, 0xFFFF, len - 16);
    } else if let Some((words, width)) = two_words(token, bytes) {
        // The first word is in lanes 0 to `width`, and the last in the `width` lanes after them.
        let packed = V::masks(kinds(words, needles));
        marks.put(packed, 0, below(width), 0);
        marks.put(packed, width, below(width), len - width);
    } else {
        for (at, &byte) in bytes.iter().enumerate() {
            match byte {
                b'&' => marks.ampersands |= 1 << at,
                b'=' => marks.equals |= 1 << at,
                b'%' | b'+' => (marks.escapes, marks.not_text) = (marks.escapes | 1 << at, marks.not_text | 1 << at),
                0x80.. => marks.not_text |= 1 << at,
                _ => {}
            }
        }
    }
    marks
}

/// The first sequence of `rest`, which is not empty, by the marks that `splitter` holds of it. The marks of the
/// sequence and of its `&` are taken out, so the caller passes the input after them next.
///
/// The masks are all that is carried from one sequence to the next, and of them only the lowest `&` and the shift
/// past it: no length, no position and no branch but the one that reads a window.
#[inline]
pub(crate) fn take_sequence(splitter: &mut Splitter, rest: &[u8]) -> Sequence {
    if splitter.ampersands == 0 {
        let marks = backend::split_window(rest);
        if marks.ampersands == 0 {
            // No marks are kept of a sequence that goes past its window.
            return long_sequence(marks, rest);
        }
        *splitter = marks;
    }
    let Splitter {
        ampersands,
        equals,
        escapes,
        not_text,
    } = *splitter;
    // The lowest `&`, or the end of the input, is among the marks, so no count is 64 and no shift is by 64.
    let end = ampersands.trailing_zeros();
    let name = equals.trailing_zeros().min(end);
    let (in_sequence, in_name) = (!(u64::MAX << end), !(u64::MAX << name));
    *splitter = Splitter {
        ampersands: ampersands >> end >> 1,
        equals: equals >> end >> 1,
        escapes: escapes >> end >> 1,
        not_text: not_text >> end >> 1,
    };
    // The bit of the `=` itself is clear in both masks, so the value needs no shift past it.
    Sequence {
        end: end as usize,
        name: name as usize,
        name_is: known(escapes & in_name == 0, not_text & in_name == 0),
        value_is: known((escapes & in_sequence) >> name == 0, (not_text & in_sequence) >> name == 0),
    }
}

/// The first sequence of `rest` where its first [`WINDOW`] bytes, of which `marks` are the marks, hold no `&`: it ends
/// at the first `&` after the window, found by the search that long input takes. What lies past the window counts as
/// unknown: the decoding of such a name or value searches it, and checks its text, as the decoding of any field does.
///
/// Out of line, so that the search stays out of the loop over the pairs of a form, which is then small enough to be
/// part of its caller.
#[inline(never)]
fn long_sequence(marks: Splitter, rest: &[u8]) -> Sequence {
    let past = rest.get(WINDOW..).unwrap_or_default();
    let end = WINDOW + scalar::find_byte(past, b'&').unwrap_or(past.len());
    let name = if marks.equals == 0 {
        let past = rest.get(WINDOW..end).unwrap_or_default();
        WINDOW + scalar::find_byte(past, b'=').unwrap_or(past.len())
    } else {
        marks.equals.trailing_zeros() as usize
    };
    let (in_name, in_value) = (below(name), !below(name));
    Sequence {
        end,
        name,
        name_is: if name <= WINDOW {
            known(marks.escapes & in_name == 0, marks.not_text & in_name == 0)
        } else {
            Known::Nothing
        },
        value_is: if end == WINDOW {
            known(marks.escapes & in_value == 0, marks.not_text & in_value == 0)
        } else {
            Known::Nothing
        },
    }
}
