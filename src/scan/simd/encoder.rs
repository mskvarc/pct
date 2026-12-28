//! Escaping: input of 32 bytes or more a step of 32 bytes at a time, and input shorter than 64 bytes whole.
//!
//! Both spell their bytes by shuffles that a table picks by the mask of those that stay. The loop tests each step
//! against the class as it goes. Short input comes with its mask: the scan that says whether there is anything to
//! escape has tested every byte, and none is tested again. Its escaping into a new vector runs inside one function
//! compiled with the vector's feature, the allocation included.
//!
//! The kernels write through pointers. Where the output of a byte goes is a sum of the lengths before it, of which the
//! compiler cannot know that three bytes for each byte of input bound it, and a check at every store costs a compare
//! and a branch for every four or eight bytes.
#![expect(clippy::inline_always, reason = "the kernels must inline into the functions compiled with each vector feature")]

#[cfg(feature = "alloc")]
use crate::scan::{
    owned::{new_short_vector, written_vector},
    room::SLACK,
};
use crate::{
    HexCase,
    scan::{
        Escapes,
        HighBytes,
        Spelling,
        TAIL,
        room::{Room, Slot},
        room_for,
        simd::{
            load::vectors,
            vector::{Expand, Words},
            wide::{STEP, Wide, low_half},
        },
    },
};
#[cfg(feature = "alloc")]
use alloc::vec::Vec;
#[cfg(feature = "alloc")]
use core::mem::MaybeUninit;

/// The most that the stores of one step reach: three bytes for each of its first 24, and 32 for the last eight.
const STEP_ROOM: usize = 3 * (STEP - 8) + 32;
const _: () = assert!(STEP_ROOM <= TAIL, "a step asks for more room than what is left of a slice is escaped into");

/// Escapes `src` into `room` thirty-two bytes at a time, as `escapes` says, and returns how many bytes it read and
/// wrote: the whole of `src`, or as many steps as leave `room` for one more. It leaves input shorter than a step to its
/// caller.
///
/// With `fits` the caller says that the output and [`SLACK`](crate::scan::room::SLACK) bytes more have room, so that no
/// step asks.
///
/// Each step is tested against the class, and shuffles that a table picks by the mask of the bytes that stay spell it,
/// so that it costs the same whatever it holds. After two steps in a row without an escape the kernel copies, twice as
/// many bytes at a time, until it meets one: a run that long is worth a branch, and escapes that are closer to each
/// other take none that depends on where they are. The bytes after the last whole step are spelled with the last step
/// of `src`, whose output starts where that of the bytes it shares with the step before does.
///
/// # Safety
///
/// `fits` is false, or the output of `src` and [`SLACK`](crate::scan::room::SLACK) bytes more fit `room`.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
pub(crate) unsafe fn encode<V: Wide>(token: V, src: &[u8], escapes: &Escapes, room: &mut Room<'_>, fits: bool) -> (usize, usize) {
    if escapes.short().1.plus {
        // SAFETY: the caller's promise is the same.
        unsafe { encode_steps::<V, true>(token, src, escapes, room, fits) }
    } else {
        // SAFETY: the caller's promise is the same.
        unsafe { encode_steps::<V, false>(token, src, escapes, room, fits) }
    }
}

/// `lanes` as they are copied: a space as `+` when `PLUS` says so.
#[inline(always)]
fn copied<V: Wide, const PLUS: bool>(lanes: V) -> V {
    if PLUS {
        lanes.xor(lanes.eq(lanes.splat(b' ')).and(lanes.splat(b' ' ^ b'+')))
    } else {
        lanes
    }
}

/// [`encode`] for an encoder that writes a space as `+`, or for one that does not.
///
/// # Safety
///
/// As for [`encode`].
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
unsafe fn encode_steps<V: Wide, const PLUS: bool>(token: V, src: &[u8], escapes: &Escapes, room: &mut Room<'_>, fits: bool) -> (usize, usize) {
    // A space that becomes `+` is copied as any byte that stays, with the bits flipped that tell the two apart.
    let class = if PLUS { escapes.class().with_byte(b' ') } else { *escapes.class() };
    let high = class.high();
    let tables = token.class(class.ascii());
    let digits = token.hex_digits(escapes.short().1.case);
    let (steps, tail) = src.as_chunks::<STEP>();
    // Where a step may still start.
    let end = if fits { usize::MAX } else { room.len() };
    let out = room.start();
    let Some(limit) = end.checked_sub(STEP_ROOM) else {
        return (0, 0);
    };
    let mut n = 0;
    let mut written = 0;
    // The bytes that stayed in the step before: none before the first, which starts a run of escapes if it holds no
    // other bytes, and no run of bytes that stay.
    let mut before = 0;
    // How many steps in a row held no byte that stays, and for how many a run of them is tried. A short run costs more
    // than it saves, so after one the next is tried later.
    let (mut crowded, mut enough) = (0, 1u32);
    loop {
        // The steps in a loop of their own, which keeps what the runs need out of its registers.
        let kept = loop {
            let Some(step) = steps.get(n) else {
                break 1;
            };
            if written > limit {
                return (n * STEP, written);
            }
            let bytes = token.load(step);
            let lanes = bytes.kept(tables, high);
            let kept = lanes.mask();
            if kept & before == u32::MAX {
                break kept;
            }
            before = kept;
            if V::ALONE && kept == 0 {
                crowded += 1;
                if crowded >= enough {
                    break kept;
                }
            } else if V::ALONE {
                crowded = 0;
            }
            n += 1;
            // SAFETY: either `STEP_ROOM` bytes are left of the room, or the whole output and the slack fit.
            written += unsafe { copied::<V, PLUS>(bytes).spell_kept(lanes, digits, kept, out.add(written)) };
        };
        let rest = steps.get(n..).unwrap_or_default();
        if kept == u32::MAX {
            // SAFETY: the caller's promise is the same for what is left, and `written` bytes of the room are used.
            let run = unsafe { copy_run::<V, PLUS>(token, rest, tables, high, out.add(written), end - written) };
            n += run;
            written += STEP * run;
            before = 0;
        } else if V::ALONE && kept == 0 {
            // SAFETY: as above.
            let run = unsafe { spell_run(token, rest, tables, high, digits, out.add(written), limit - written) };
            n += run;
            written += 3 * STEP * run;
            before = 1;
            crowded = 0;
            enough = if run < 4 { enough.saturating_mul(4) } else { 1 };
        } else {
            break;
        }
    }
    let Some(last) = src.last_chunk::<STEP>() else {
        return (0, 0);
    };
    if tail.is_empty() {
        return (src.len(), written);
    }
    if written > limit {
        return (n * STEP, written);
    }
    let bytes = token.load(last);
    let lanes = bytes.kept(tables, high);
    let kept = lanes.mask();
    // The bytes that the steps before have spelled, and what they gave.
    let shared = STEP - tail.len();
    let start = written - shared - 2 * (!kept & ((1 << shared) - 1)).count_ones() as usize;
    // SAFETY: as in the loop, from a place that is not further on.
    let len = unsafe { copied::<V, PLUS>(bytes).spell_kept(lanes, digits, kept, out.add(start)) };
    (src.len(), start + len)
}

/// Writes the steps at the start of `steps` that hold no byte that stays, the first of which is known to be one, to
/// `out`, and returns how many there were. The next is written while at most `left` bytes are used.
///
/// # Safety
///
/// Three bytes for each byte of a step that starts no further than `left` bytes from `out` are writable.
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
#[inline(always)]
unsafe fn spell_run<V: Wide>(token: V, steps: &[[u8; STEP]], tables: V::Class, high: HighBytes, digits: V::Digits, out: *mut u8, left: usize) -> usize {
    let mut done = 0;
    for step in steps {
        let bytes = token.load(step);
        let start = 3 * STEP * done;
        if done > 0 && (start > left || bytes.kept(tables, high).any()) {
            break;
        }
        // SAFETY: the step starts no further on than the caller allows, and gives three bytes for each of its own.
        unsafe {
            bytes.spell_alone(digits, out.add(start));
        }
        done += 1;
    }
    done
}

/// Copies the first of `steps`, which needs no escape, and the pairs after it that need none to `out`, as far as `left`
/// bytes last, and returns how many steps that is. It may have written the pair after them too.
///
/// # Safety
///
/// `left` bytes from `out` on are writable, 32 at least, or the output of all `steps`.
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
#[inline(always)]
unsafe fn copy_run<V: Wide, const PLUS: bool>(token: V, steps: &[[u8; STEP]], tables: V::Class, high: HighBytes, out: *mut u8, left: usize) -> usize {
    let Some((first, rest)) = steps.split_first() else {
        return 0;
    };
    // SAFETY: the output of a step has 32 bytes at least, and there is room for that many.
    unsafe {
        copied::<V, PLUS>(token.load(first)).store(out);
    }
    let mut done = 1;
    for [first, second] in rest.as_chunks::<2>().0 {
        if STEP * (done + 2) > left {
            break;
        }
        let (first, second) = (token.load(first), token.load(second));
        // SAFETY: the output of a pair has 64 bytes at least, and there is room for that many from here on.
        unsafe {
            copied::<V, PLUS>(first).store(out.add(STEP * done));
        }
        // SAFETY: as above, the second half of the 64 bytes.
        unsafe {
            copied::<V, PLUS>(second).store(out.add(STEP * (done + 1)));
        }
        if !first.kept(tables, high).and(second.kept(tables, high)).all() {
            break;
        }
        done += 2;
    }
    done
}

/// The upper-case hex digits.
static UPPER_DIGITS: [u8; 16] = *b"0123456789ABCDEF";
/// The lower-case hex digits.
static LOWER_DIGITS: [u8; 16] = *b"0123456789abcdef";

/// The sixteen hex digits in `case`, the table a vector looks the digits of each lane up in.
#[inline(always)]
pub(crate) const fn hex_digits(case: HexCase) -> &'static [u8; 16] {
    match case {
        HexCase::Upper => &UPPER_DIGITS,
        HexCase::Lower => &LOWER_DIGITS,
    }
}

/// `lanes` as [`copied`] gives them when `plus` says that a space becomes `+`, and the mask of those spaces.
#[inline(always)]
fn plus_of<V: Expand>(lanes: V, plus: bool) -> (V, u64) {
    if !plus {
        return (lanes, 0);
    }
    let spaces = lanes.eq(lanes.splat(b' '));
    (lanes.xor(spaces.and(lanes.splat(b' ' ^ b'+'))), spaces.mask())
}

/// Escapes the bytes of `src`, which fills `N` sixteens, that `stops` marks, as `spelling` says, and writes them from
/// `out` on; returns the length of the output, or `None` for fewer than four bytes.
///
/// The sixteens hold the input in order with zeros past its end, which are copied, and then dropped from the length. Up
/// to eight bytes lie in one word, and only that one is spelled.
///
/// # Safety
///
/// `src` has at most `16 * N` bytes, and from `out` on the [`room_for`](crate::scan::room_for) `N` sixteens is
/// writable, or the output, a byte for each that `src` lacks of `16 * N`, and [`SLACK`](crate::scan::room::SLACK) more.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
unsafe fn escape_sixteens<V: Wide, const N: usize>(token: V, src: &[u8], stops: u64, spelling: Spelling, out: *mut u8) -> Option<usize> {
    let half = token.half();
    let digits = token.hex_digits(spelling.case);
    if N == 1
        && let Some(word) = one_word(src)
    {
        let (lanes, spaces) = plus_of(half.words(word, 0), spelling.plus);
        let [kept, ..] = (!stops | spaces).to_le_bytes();
        // SAFETY: there is room for more than 32 bytes.
        let len = unsafe { token.spell_eight(lanes, digits, kept, out) };
        return Some(len - (8 - src.len()));
    }
    let mut sixteens = vectors::<V::Half, N>(half, src)?;
    let mut kept = !stops;
    for (n, lanes) in sixteens.iter_mut().enumerate() {
        let (copied, spaces) = plus_of(*lanes, spelling.plus);
        *lanes = copied;
        kept |= spaces << (16 * n);
    }
    let (pairs, last) = sixteens.as_chunks::<2>();
    let mut len = 0;
    for pair in pairs {
        // SAFETY: the sixteens before gave at most 48 bytes each, and the room for all of them is that and eight bytes
        // more, which ends 32 bytes past where the output of the last eight bytes can start.
        let more = unsafe { token.join(*pair).spell(digits, low_half(kept), out.add(len)) };
        len += more;
        kept >>= STEP;
    }
    if let [last] = last {
        // SAFETY: as above.
        let more = unsafe { token.spell_sixteen(*last, digits, kept, out.add(len)) };
        len += more;
    }
    Some(len.saturating_sub(16 * N - src.len()))
}

/// Input of four to eight bytes in order in one word, with zeros past its end: the last four moved to where the first
/// four end. `None` for any other length.
#[inline(always)]
fn one_word(src: &[u8]) -> Option<u64> {
    match (src.len(), src.first_chunk::<4>(), src.last_chunk::<4>()) {
        (4..=8, Some(first), Some(last)) => Some(u64::from(u32::from_le_bytes(*first)) | u64::from(u32::from_le_bytes(*last)) << (8 * (src.len() - 4))),
        _ => None,
    }
}

/// Escapes the bytes of `src`, which fills `N` sixteens, that `stops` marks, as `spelling` says, into `out`, and
/// returns the length of the output.
#[inline(always)]
pub(crate) fn escape_small<V: Wide, const N: usize, const ROOM: usize>(token: V, src: &[u8], stops: u64, spelling: Spelling, mut out: Slot<'_, ROOM>) -> usize {
    const { assert!(ROOM >= room_for(N), "the room is that of the number of sixteens") };
    if src.len() > 16 * N {
        return 0;
    }
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    // SAFETY: the array has the room for `N` sixteens, which `src` does not exceed.
    let escaped = unsafe { escape_sixteens::<V, N>(token, src, stops, spelling, out.start()) };
    match escaped {
        Some(len) => len,
        None => escape_fewest(src, stops, spelling, out.room()),
    }
}

/// Escapes the bytes of `src`, which fills `N` sixteens, that `stops` marks, as `spelling` says, into a new vector,
/// through a buffer of the `ROOM` that this takes.
#[cfg(feature = "alloc")]
#[inline(always)]
fn new_text<V: Wide, const N: usize, const ROOM: usize>(token: V, src: &[u8], stops: u64, spelling: Spelling) -> Vec<u8> {
    if N == 1 && src.len() < 4 {
        return new_fewest(src, stops, spelling);
    }
    let most = src.len() + 2 * stops.count_ones() as usize;
    if N > 1 && most > 48 {
        // Straight into the vector: a buffer would be read back by `memcpy` in pieces that lie across its stores, which
        // wait for them. The length is that of the output, or a little more where a space becomes `+`.
        let mut output = Vec::with_capacity(most + (16 * N).saturating_sub(src.len()) + SLACK);
        #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
        // SAFETY: the vector has room for one byte for each lane of the `N` sixteens and two more for each that `stops`
        // marks, which is all the output there can be, and for the 24 bytes that the stores reach past it at most.
        let len = unsafe { escape_sixteens::<V, N>(token, src, stops, spelling, output.as_mut_ptr()) };
        #[expect(unsafe_code, reason = "the kernel says how many bytes it wrote")]
        // SAFETY: the kernel wrote the first `len` bytes, all of which lie in the capacity.
        unsafe {
            output.set_len(len.unwrap_or_default());
        }
        return output;
    }
    let mut out = [MaybeUninit::uninit(); ROOM];
    let len = escape_small::<V, N, ROOM>(token, src, stops, spelling, Slot::of(&mut out));
    #[expect(unsafe_code, reason = "a kernel says how many bytes it wrote")]
    // SAFETY: the kernel wrote the first `len` bytes of `out`.
    let output = unsafe { new_short_vector(&out, len) };
    output
}

/// [`escape_small`] of fewer than four bytes, which fill no vector: each byte's output is stored as one four-byte word,
/// whose unused bytes the next one overwrites. Out of line, so that the loop costs the kernel no register.
#[inline(never)]
pub(super) fn escape_fewest(src: &[u8], stops: u64, spelling: Spelling, mut out: Room<'_>) -> usize {
    let words = spelling.words();
    let mut written = 0;
    for (at, &byte) in src.iter().enumerate() {
        #[expect(clippy::indexing_slicing, reason = "a byte indexes one of the 256 entries")]
        let escape = words[usize::from(byte)];
        let word = if stops >> at & 1 == 0 { u32::from(byte) | 1 << 24 } else { escape }.to_le_bytes();
        if !out.word(written, &word) {
            break;
        }
        let [.., len] = word;
        written += usize::from(len);
    }
    written
}

/// [`escape_fewest`] into a new vector, with a buffer of its own, so that the call and its answer cost the kernel no
/// register.
#[cfg(feature = "alloc")]
#[cold]
#[inline(never)]
pub(super) fn new_fewest(src: &[u8], stops: u64, spelling: Spelling) -> Vec<u8> {
    let mut out = [MaybeUninit::uninit(); 16];
    let len = escape_fewest(src, stops, spelling, Room::buffer(&mut out));
    #[expect(unsafe_code, reason = "the escaping says how many bytes it wrote")]
    // SAFETY: the escaping wrote the first `len` bytes of `out`.
    let output = unsafe { written_vector(&out, len) };
    output
}

/// Escapes the bytes of `src`, at most sixteen, that `stops` marks, as `spelling` says, into a new vector.
#[cfg(feature = "alloc")]
#[inline(always)]
pub(crate) fn escape_one<V: Wide>(token: V, src: &[u8], stops: u64, spelling: Spelling) -> Vec<u8> {
    new_text::<V, 1, { room_for(1) }>(token, src, stops, spelling)
}

/// Escapes the bytes of `src`, 17 to 63, that `stops` marks, as `spelling` says, into a new vector.
#[cfg(feature = "alloc")]
#[inline(always)]
pub(crate) fn escape_more<V: Wide>(token: V, src: &[u8], stops: u64, spelling: Spelling) -> Vec<u8> {
    match src.len() {
        0..=32 => new_text::<V, 2, { room_for(2) }>(token, src, stops, spelling),
        33..=48 => new_text::<V, 3, { room_for(3) }>(token, src, stops, spelling),
        _ => new_text::<V, 4, { room_for(4) }>(token, src, stops, spelling),
    }
}
