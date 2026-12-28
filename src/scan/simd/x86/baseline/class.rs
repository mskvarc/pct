//! The class test of the SSE2 level.
//!
//! SSE2 has no table lookup, and compares for each range of a class cost more than what they replace. But every class
//! of text passes the letters and the digits, and nearly every one passes `-`, `.`, `_` and `~`, which together are
//! most of any text. Five compares find them, and the bitmap answers for each byte that is left. A class that does not
//! pass every letter and digit is tested a byte at a time.
#![expect(clippy::inline_always, reason = "the kernels must inline into the function compiled with SSE2")]

use crate::scan::{
    AsciiBits,
    HighBytes,
    ScanClass,
    scalar,
    simd::{
        load::two_words,
        vector::Vector,
        x86::vector::{Baseline, Sse},
    },
};

/// The vector of this level.
type Lanes = Sse<Baseline>;

/// The digits among the bytes below 64.
const DIGITS: u64 = 0x03FF_0000_0000_0000;
/// The letters among the bytes from 64 on.
const LETTERS: u64 = 0x07FF_FFFE_07FF_FFFE;

/// `-` and `.` among the bytes below 64.
const DOTS: u64 = 1 << b'-' | 1 << b'.';
/// `_` among the bytes from 64 on.
const UNDERSCORE: u64 = 1 << (b'_' - 64);
/// `~` among the bytes from 64 on.
const TILDE: u64 = 1 << (b'~' - 64);

/// What the compares of [`Lanes::usual`] take to find `-`, `.`, `_` and `~`, or to find none of them.
#[repr(C, align(16))]
pub(in crate::scan::simd::x86) struct Marks {
    /// The byte below `-` where `-` and `.` are at the top of the signed bytes, or the highest one, above which is
    /// none.
    pub(in crate::scan::simd::x86) below_dots: [u8; 16],
    /// `_`, or a letter.
    pub(in crate::scan::simd::x86) underscore: [u8; 16],
    /// `~`, or a letter.
    pub(in crate::scan::simd::x86) tilde: [u8; 16],
}

/// For a class that passes `-`, `.`, `_` and `~`.
static ALL_MARKS: Marks = Marks {
    below_dots: [0x7F - 2; 16],
    underscore: [b'_'; 16],
    tilde: [b'~'; 16],
};
/// For a class that passes `-`, `.` and `_`, and not `~`.
static NO_TILDE: Marks = Marks {
    tilde: [b'a'; 16],
    ..ALL_MARKS
};
/// For any other class.
static NO_MARKS: Marks = Marks {
    below_dots: [0x7F; 16],
    underscore: [b'a'; 16],
    tilde: [b'a'; 16],
};

/// What finds the usual bytes that the class of the ASCII bytes `ascii` passes, or `None` when it does not pass every
/// letter and digit.
#[inline(always)]
const fn marks_of(ascii: AsciiBits) -> Option<&'static Marks> {
    let [low, upper] = ascii.words();
    if !low & (DIGITS | DOTS) | !upper & (LETTERS | UNDERSCORE) == 0 {
        Some(if upper & TILDE == 0 { &NO_TILDE } else { &ALL_MARKS })
    } else if passes_alphanumerics(ascii) {
        Some(&NO_MARKS)
    } else {
        None
    }
}

/// Whether the class of the ASCII bytes `ascii` passes every ASCII letter and digit.
#[inline(always)]
const fn passes_alphanumerics(ascii: AsciiBits) -> bool {
    let [low, upper] = ascii.words();
    !low & DIGITS | !upper & LETTERS == 0
}

/// The bytes among those that `unsure` marks, counted from `bytes` on, that `class` does not pass.
///
/// # Safety
///
/// Every byte that `unsure` marks is readable.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that reads through a pointer")]
unsafe fn refused(bytes: *const u8, mut unsure: u64, class: &ScanClass) -> u64 {
    let mut refused = 0;
    while unsure != 0 {
        let at = unsure.trailing_zeros();
        unsure &= unsure - 1;
        // SAFETY: the caller says that the byte is readable.
        let byte = unsafe { *bytes.add(at as usize) };
        refused |= u64::from(!class.passes(byte)) << at;
    }
    refused
}

/// The bytes from `bytes` on that `class` does not pass, among those that `others` marks as neither letters nor digits,
/// and of which `high` marks the ones that are not ASCII.
///
/// # Safety
///
/// Every byte that `others` marks is readable.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that reads through a pointer")]
unsafe fn stops_among(bytes: *const u8, others: u64, high: u64, class: &ScanClass) -> u64 {
    let known = match class.high() {
        HighBytes::Stop => high,
        HighBytes::Pass => 0,
    };
    // SAFETY: the caller's promise is the same.
    let refused = unsafe { refused(bytes, others & !high, class) };
    known | refused
}

/// The vectors of `block`.
#[inline(always)]
fn vectors(token: Lanes, block: &[u8; 64]) -> [Lanes; 4] {
    let (chunks, _) = Lanes::split(block);
    let mut lanes = [token; 4];
    for (lanes, chunk) in lanes.iter_mut().zip(chunks) {
        *lanes = token.load(chunk);
    }
    lanes
}

/// The mask of the bytes of `block` that `class`, whose usual bytes `marks` finds, does not pass.
#[inline(always)]
fn block_stops(token: Lanes, block: &[u8; 64], class: &ScanClass, marks: &Marks) -> u64 {
    let lanes = vectors(token, block);
    let mut usual = lanes;
    for lanes in &mut usual {
        *lanes = lanes.usual(marks);
    }
    let others = !Lanes::masks(usual);
    if others == 0 {
        return 0;
    }
    #[expect(unsafe_code, reason = "a kernel that reads through a pointer")]
    // SAFETY: a mask of 64 bits marks bytes of the block alone.
    let stops = unsafe { stops_among(block.as_ptr(), others, Lanes::masks(lanes), class) };
    stops
}

/// The mask of the bytes of `block` that `class` does not pass, a byte at a time, for a class of any bytes.
#[inline(never)]
fn block_stops_bytewise(block: &[u8; 64], class: &ScanClass) -> u64 {
    block.iter().rev().fold(0, |mask, &byte| mask << 1 | u64::from(!class.passes(byte)))
}

/// The most ranges beside the letters and the digits that [`Ranges`] holds.
const MOST: usize = 8;

/// The bytes that a class passes beside the letters and the digits, as ranges of bytes that it passes.
#[derive(Clone, Copy)]
struct Ranges {
    /// What moves each range to the top of the signed bytes, and the byte below it there.
    bounds: [(Lanes, Lanes); MOST],
    /// How many there are.
    count: usize,
}

impl Ranges {
    /// No ranges.
    #[inline(always)]
    const fn none(token: Lanes) -> Ranges {
        Ranges {
            bounds: [(token, token); MOST],
            count: 0,
        }
    }

    /// Adds the bytes from `first` to before `end`, or gives `None` when there is no place for one more range.
    #[inline(always)]
    fn push(&mut self, token: Lanes, first: u32, end: u32) -> Option<()> {
        let slot = self.bounds.get_mut(self.count)?;
        self.count += 1;
        // Both wrap as the lanes do.
        let [shift, ..] = 0x80u32.wrapping_sub(end).to_le_bytes();
        let [below, ..] = 0x7Fu32.wrapping_sub(end - first).to_le_bytes();
        *slot = (token.splat(shift), token.splat(below));
        Some(())
    }

    /// Adds the ranges of `class`, which passes every letter and digit, or gives `None` when they are more than
    /// [`MOST`].
    ///
    /// A range starts at a byte that is no letter and no digit and goes on for as long as the class passes what
    /// follows, letters and digits among it.
    #[inline(always)]
    fn fill(&mut self, token: Lanes, class: &ScanClass) -> Option<()> {
        let [low, upper] = class.ascii().words();
        let passed = u128::from(upper) << 64 | u128::from(low);
        let mut left = passed & !(u128::from(LETTERS) << 64 | u128::from(DIGITS));
        while left != 0 {
            let first = left.trailing_zeros();
            // The first byte from there on that the class does not pass; no range reaches past ASCII.
            let end = first + (!(passed >> first)).trailing_zeros().min(128 - first);
            self.push(token, first, end)?;
            left &= u128::MAX.checked_shl(end).unwrap_or(0);
        }
        match class.high() {
            HighBytes::Pass => self.push(token, 0x80, 0x100),
            HighBytes::Stop => Some(()),
        }
    }

    /// The mask of the bytes of `block` that the class does not pass.
    #[inline(always)]
    fn stops(&self, token: Lanes, block: &[u8; 64]) -> u64 {
        let lanes = vectors(token, block);
        let mut passed = lanes;
        for lanes in &mut passed {
            *lanes = lanes.alphanumeric();
        }
        for &(shift, below) in self.bounds.iter().take(self.count) {
            for (passed, lanes) in passed.iter_mut().zip(&lanes) {
                *passed = passed.or(lanes.in_range(shift, below));
            }
        }
        !Lanes::masks(passed)
    }
}

/// How blocks are tested against a class.
#[derive(Clone, Copy)]
enum Test {
    /// By compares alone: the class passes all letters and digits and a few ranges more, which are ready.
    Ranges,
    /// By compares for the usual bytes that the class passes, and its bitmap for each other byte.
    Others(&'static Marks),
    /// By the bitmap for every byte: the class does not pass every letter and digit.
    Bytes,
}

/// A class with the way to test blocks against it.
#[derive(Clone, Copy)]
pub(super) struct Tested<'a> {
    /// The class.
    class: &'a ScanClass,
    /// How it is tested.
    test: Test,
    /// The ranges for [`Test::Ranges`].
    ranges: Ranges,
}

impl<'a> Tested<'a> {
    /// `class` with the way to test `len` bytes against it: to make the ranges ready takes about as long as to look at
    /// the other bytes of a block or two.
    #[inline(always)]
    pub(super) fn new(token: Lanes, class: &'a ScanClass, len: usize) -> Tested<'a> {
        let mut ranges = Ranges::none(token);
        let test = match marks_of(class.ascii()) {
            None => Test::Bytes,
            Some(_) if len >= 128 && ranges.fill(token, class).is_some() => Test::Ranges,
            Some(marks) => Test::Others(marks),
        };
        Tested { class, test, ranges }
    }

    /// The mask of the bytes of `block` that the class does not pass.
    #[inline(always)]
    pub(super) fn stops(&self, token: Lanes, block: &[u8; 64]) -> u64 {
        match self.test {
            Test::Ranges => self.ranges.stops(token, block),
            Test::Others(marks) => block_stops(token, block, self.class, marks),
            Test::Bytes => block_stops_bytewise(block, self.class),
        }
    }
}

/// The bytes of `lanes` that are usual ones by `marks`, and those that are not ASCII, as the masks of each vector moved
/// to the place in the input that it was read from. `None` when every lane is a usual byte.
///
/// The number of vectors is a constant, so that they stay in registers.
#[inline(always)]
fn usual_of<const N: usize>(token: Lanes, lanes: [Lanes; N], places: [usize; N], marks: &Marks) -> Option<(u64, u64)> {
    let (mut usual, mut all) = (lanes, token.splat(0xFF));
    for lanes in &mut usual {
        *lanes = lanes.usual(marks);
        all = all.and(*lanes);
    }
    if all.all() {
        return None;
    }
    let (mut mask, mut beyond) = (0, 0);
    for ((usual, lanes), place) in usual.iter().zip(&lanes).zip(places) {
        mask |= usual.mask() << place;
        beyond |= lanes.mask() << place;
    }
    Some((mask, beyond))
}

/// The bytes of `hay`, shorter than 64 bytes, that the class of the ASCII bytes `ascii` and the treatment `high` of
/// non-ASCII bytes does not pass, as one bit each from bit 0 on.
///
/// Whether every byte is a usual one comes first and alone, in one test of all lanes: most text has no other byte.
/// Every byte is in a lane, and some are in two: two vectors overlap up to 31 bytes, and four from there on.
#[inline(always)]
pub(crate) fn stops_small(token: Lanes, hay: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    let len = hay.len();
    let Some(marks) = marks_of(ascii) else {
        return scalar::stops_of_few(hay, ascii, high);
    };
    let found = if let (Some([a, b]), Some([c, d])) = (hay.first_chunk::<32>().map(halves), hay.last_chunk::<32>().map(halves)) {
        let lanes = [token.load(a), token.load(b), token.load(c), token.load(d)];
        usual_of(token, lanes, [0, 16, len - 32, len - 16], marks)
    } else if let (Some(first), Some(last)) = (hay.first_chunk::<16>(), hay.last_chunk::<16>()) {
        usual_of(token, [token.load(first), token.load(last)], [0, len - 16], marks)
    } else if let Some((lanes, half)) = two_words(token, hay) {
        let part = (1 << half) - 1;
        let place = |mask: u64| mask & part | (mask >> half & part) << (len - half);
        usual_of(token, [lanes], [0], marks).map(|(usual, beyond)| (place(usual), place(beyond)))
    } else {
        return scalar::stops_of_few(hay, ascii, high);
    };
    let Some((usual, beyond)) = found else {
        return 0;
    };
    let others = !usual & ((1 << len) - 1);
    #[expect(unsafe_code, reason = "a kernel that reads through a pointer")]
    // SAFETY: no bit from the length of the input on is set.
    let stops = unsafe { stops_among(hay.as_ptr(), others, beyond, &ScanClass::from_ascii(ascii, high)) };
    stops
}

/// The two sixteens of `bytes`.
#[inline(always)]
const fn halves(bytes: &[u8; 32]) -> [&[u8; 16]; 2] {
    match bytes.as_chunks().0 {
        [first, second] => [first, second],
        _ => [&[0; 16]; 2],
    }
}

/// The position of the first byte of `hay` that `class` does not pass, or the length of `hay`.
#[inline(always)]
pub(crate) fn find_stop(token: Lanes, hay: &[u8], class: &ScanClass) -> usize {
    let Some(last) = hay.last_chunk::<64>() else {
        let stops = stops_small(token, hay, class.ascii(), class.high());
        return if stops == 0 { hay.len() } else { stops.trailing_zeros() as usize };
    };
    let tested = Tested::new(token, class, hay.len());
    let (blocks, _) = hay.as_chunks::<64>();
    for (n, block) in blocks.iter().enumerate() {
        let stops = tested.stops(token, block);
        if stops != 0 {
            return n * 64 + stops.trailing_zeros() as usize;
        }
    }
    // The last block overlaps the one before, in which nothing stops.
    let stops = tested.stops(token, last);
    if stops == 0 {
        hay.len()
    } else {
        hay.len() - 64 + stops.trailing_zeros() as usize
    }
}

/// The number of bytes of `hay` that `class` does not pass.
#[inline(always)]
pub(crate) fn count_stops(token: Lanes, hay: &[u8], class: &ScanClass) -> usize {
    let Some(last) = hay.last_chunk::<64>() else {
        return stops_small(token, hay, class.ascii(), class.high()).count_ones() as usize;
    };
    let tested = Tested::new(token, class, hay.len());
    let (blocks, tail) = hay.as_chunks::<64>();
    let mut count = 0;
    for block in blocks {
        count += tested.stops(token, block).count_ones() as usize;
    }
    if !tail.is_empty() {
        // The last block without the bytes that are counted.
        count += (tested.stops(token, last) >> (64 - tail.len())).count_ones() as usize;
    }
    count
}

#[cfg(test)]
mod tests {
    use crate::scan::{
        HighBytes,
        ScanClass,
        backends::{count_stops, find_stops},
        scalar,
        simd::x86::baseline::class::{DIGITS, LETTERS, MOST},
    };
    use std::vec::Vec;

    /// Classes that pass every letter and digit, and each other ASCII byte when the bit of its place among them is set
    /// in one of `patterns`: from none to so many ranges that the class is tested by its bitmap.
    fn classes() -> Vec<ScanClass> {
        let alphanumerics = u128::from(LETTERS) << 64 | u128::from(DIGITS);
        let patterns = [
            0,
            u128::MAX,
            u128::MAX / 3,
            u128::MAX / 15,
            u128::MAX / 255,
            1 << 127,
            1,
            0x9E37_79B9_7F4A_7C15_F39C_C060_5CED_C834,
            0x2545_F491_4F6C_DD1D_0123_4567_89AB_CDEF,
        ];
        let both = |pattern| [HighBytes::Stop, HighBytes::Pass].map(|high| ScanClass::new(alphanumerics | pattern, high));
        patterns.into_iter().flat_map(both).collect()
    }

    #[test]
    fn some_class_has_more_ranges_than_the_level_holds() {
        let starts = |class: &ScanClass| (1..128u8).filter(|&byte| class.passes(byte) && !class.passes(byte - 1)).count();
        assert!(classes().iter().any(|class| starts(class) > 2 * MOST), "no class takes the way for many ranges");
        assert!(classes().iter().any(|class| starts(class) < MOST), "no class takes the way for few ranges");
    }

    #[test]
    fn every_byte_is_found_and_counted_under_classes_that_pass_letters_and_digits() {
        let bytes: Vec<u8> = (0..=255).collect();
        for class in &classes() {
            for byte in (0..=255u8).step_by(if cfg!(miri) { 37 } else { 1 }) {
                // Below and above the length from which the ranges are made, with the byte in every part of a block.
                for (len, at) in [(5, 3), (40, 17), (100, 70), (128, 0), (150, 63), (200, 131), (200, 199)] {
                    let mut text = std::vec![b'a'; len];
                    text[at] = byte;
                    let expected = scalar::find_stop(&text, class);
                    for (name, find_stop) in find_stops() {
                        assert_eq!(find_stop(&text, class), expected, "{name} {class:?} {byte:#x} at {at} of {len}");
                    }
                }
            }
            for start in (0..128).step_by(if cfg!(miri) { 37 } else { 1 }) {
                let expected = scalar::count_stops(&bytes[start..], class);
                for (name, count_stops) in count_stops() {
                    assert_eq!(count_stops(&bytes[start..], class), expected, "{name} {class:?} from {start}");
                }
            }
        }
    }
}
