//! Escaping: input of any length sixteen bytes at a time, and input shorter than 64 bytes whole.
//!
//! Both spell eight bytes by two shuffles that a table picks by the mask of those to escape. The loop tests each vector
//! against the class as it goes. Short input comes with its mask: the scan that says whether there is anything to escape
//! has tested every byte, and none is tested again. Its escaping into a new string runs inside one function compiled
//! with the vector's feature, the allocation included.
#![expect(clippy::inline_always, reason = "the kernels must inline into the functions compiled with each vector feature")]

#[cfg(feature = "alloc")]
use crate::scan::{
    owned::{new_short_vector, new_vector, text_of},
    room_for,
};
use crate::{
    HexCase,
    scan::{
        Escapes,
        HighBytes,
        Spelling,
        simd::{
            load::{SLIDE, gather, vectors},
            stops::{kept, stop_mask},
            vector::{Expand, ONES},
        },
    },
};
#[cfg(feature = "alloc")]
use alloc::string::String;
use core::hint;

/// For every set of escaped bytes among eight, as a mask, the output of the eight bytes as indices into 32 bytes: the
/// eight bytes as they are copied (0 to 7), their high hex digits (8 to 15), their low hex digits (16 to 23) and `%`
/// (24 to 31). The indices fill two vectors.
const EXPANSIONS: &[[[u8; 16]; 2]; 256] = &expansions();

/// Builds [`EXPANSIONS`], each entry as two `u128` so that no index can go out of range.
const fn expansions() -> [[[u8; 16]; 2]; 256] {
    let mut table = [[[0; 16]; 2]; 256];
    let mut rest = table.as_mut_slice();
    let mut mask = 0u32;
    while let [entry, tail @ ..] = rest {
        let (mut front, mut back, mut len) = (0u128, 0u128, 0u32);
        let mut lane = 0u32;
        while lane < 8 {
            let spelled = if mask >> lane & 1 == 0 { [lane, 0, 0] } else { [24, 8 + lane, 16 + lane] };
            let count = if mask >> lane & 1 == 0 { 1 } else { 3 };
            let mut k = 0;
            while k < count {
                let index = match k {
                    0 => spelled[0],
                    1 => spelled[1],
                    _ => spelled[2],
                };
                if len < 16 {
                    front |= (index as u128) << (8 * len);
                } else {
                    back |= (index as u128) << (8 * (len - 16));
                }
                len += 1;
                k += 1;
            }
            lane += 1;
        }
        *entry = [front.to_le_bytes(), back.to_le_bytes()];
        mask += 1;
        rest = tail;
    }
    table
}

/// Writes the output of eight bytes to the start of `out` and returns its length: the entry of [`EXPANSIONS`] for
/// `mask`, the bytes to escape, picks it from `copied`, the bytes as copied and their high digits, and `escape`, their
/// low digits and `%`. Both stores of 16 bytes are made whatever the length, so `out` needs 32 bytes of room.
///
/// The length comes from a table of its own, two bytes more for each bit of `mask`. Kept in a spare lane of the entry it
/// would come out of a vector register, and that move takes longer than a load and holds up where the next output goes.
#[inline(always)]
fn spell<V: Expand>(token: V, copied: V, escape: V, mask: u8, out: &mut [u8]) -> usize {
    #[expect(clippy::indexing_slicing, reason = "a byte indexes one of the 256 entries")]
    let ([front, back], ones) = (&EXPANSIONS[usize::from(mask)], ONES[usize::from(mask)]);
    if let Some((head, tail)) = out.first_chunk_mut::<32>().map(|room| room.split_at_mut(16))
        && let (Some(head), Some(tail)) = (head.first_chunk_mut::<16>(), tail.first_chunk_mut::<16>())
    {
        V::shuffle(copied, escape, token.load(front)).store(head);
        V::shuffle(copied, escape, token.load(back)).store(tail);
    }
    8 + 2 * usize::from(ones)
}

/// The chunks in a row without an escape at which the escaping kernel hands the run to its caller's copy, after writing
/// the last of them. Enough that runs between the escapes of URLs and text stay in the kernel, whose loop then exits
/// only at the end.
pub(crate) const RUN: u32 = 3;

/// Writes the output of the lanes of `v` that `lanes` marks to `out`, as the tables and constants of [`encode`] say,
/// and returns its length.
#[inline(always)]
#[expect(clippy::too_many_arguments, reason = "the constants of the kernel stay in registers across its calls")]
fn expand<V: Expand>(token: V, v: V, lanes: u64, tables: (V, V), high: HighBytes, digits: V, plus: (V, V), out: &mut [u8; 56]) -> usize {
    let (space, flip) = plus;
    let spaces = v.eq(token.splat(b' ')).and(space);
    let escaped = stop_mask(kept(v, tables.0, tables.1, high).or(spaces)) & lanes;
    let (high_digits, low_digits) = v.digits(digits);
    let (copied_front, copied_back) = v.xor(spaces.and(flip)).halves(high_digits);
    let (escape_front, escape_back) = low_digits.halves(token.splat(b'%'));
    let [front, back, ..] = escaped.to_le_bytes();
    let len = spell(token, copied_front, escape_front, front, out);
    len + spell(token, copied_back, escape_back, back, out.get_mut(len..).unwrap_or_default())
}

/// Escapes `src` into `out` sixteen bytes at a time, as `escapes` says, and returns how many bytes it read and wrote.
///
/// Each chunk is tested against the class, and its two halves of eight bytes are spelled by shuffles that
/// [`EXPANSIONS`] picks by the mask of escaped bytes, so a chunk costs the same whatever it holds. The bytes after the
/// last whole chunk are the end of the last sixteen bytes of `src`, moved to the front, and input of four to fifteen
/// bytes is gathered from overlapping words; the lanes past the input count as copied and are dropped from the output.
/// The kernel stops after [`RUN`] chunks in a row that it copied whole, so that the caller copies the rest of that run,
/// and when fewer than 56 bytes of `out` are left, before a chunk or before the end. Input of fewer than four bytes is
/// left to the caller.
#[inline(always)]
pub(crate) fn encode<V: Expand>(token: V, src: &[u8], escapes: &Escapes, out: &mut [u8]) -> (usize, usize) {
    let class = escapes.class();
    let tables = token.tables(class.ascii());
    let high = class.high();
    let (digits, plus) = spelled(token, escapes.spelling());
    let (chunks, tail) = src.as_chunks::<16>();
    let mut written = 0;
    let mut clean = 0;
    for (n, chunk) in chunks.iter().enumerate() {
        let Some(room) = out.get_mut(written..).and_then(<[u8]>::first_chunk_mut::<56>) else {
            return (n * 16, written);
        };
        let wrote = expand(token, token.load(chunk), 0xFFFF, tables, high, digits, plus, room);
        written += wrote;
        // Chunks copied whole in a row, counted without a branch; a long run of them goes back to the caller, which
        // copies the rest of it faster, and the exit stays predictable where escapes are a few chunks apart.
        clean = hint::select_unpredictable(wrote == 16, clean + 1, 0);
        if clean >= RUN {
            return ((n + 1) * 16, written);
        }
    }
    let done = chunks.len() * 16;
    let len = tail.len();
    let gathered = if let (Some(last), Some(slide)) = (src.last_chunk::<16>(), SLIDE.get(16 - len..).and_then(<[u8]>::first_chunk::<16>)) {
        token.load(last).pick(token.load(slide))
    } else {
        let Some(gathered) = gather(token, src) else {
            return (done, written);
        };
        gathered
    };
    match out.get_mut(written..).and_then(<[u8]>::first_chunk_mut::<56>) {
        Some(room) if len > 0 => {
            let wrote = expand(token, gathered, (1 << len) - 1, tables, high, digits, plus, room);
            (src.len(), written + wrote - (16 - len))
        }
        Some(_) | None => (done, written),
    }
}

/// The hex digits of `spelling` as a vector, and the lanes and bits that turn a space into `+`: every lane set when a
/// space becomes `+`, and none otherwise.
#[inline(always)]
fn spelled<V: Expand>(token: V, spelling: Spelling) -> (V, (V, V)) {
    let plus = if spelling.plus {
        (token.splat(0xFF), token.splat(b' ' ^ b'+'))
    } else {
        (token.splat(0), token.splat(0))
    };
    (token.load(hex_digits(spelling.case)), plus)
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

/// Escapes the bytes of `src`, which fills `N` vectors as [`vectors`] says, that `stops` marks, as `spelling` says, into
/// `out`, and returns the length of the output, or `None` for fewer than four bytes. `ROOM` is
/// [`room_for`](crate::scan::room_for) of `N`.
#[inline(always)]
fn escape_vectors<V: Expand, const N: usize, const ROOM: usize>(token: V, src: &[u8], stops: u64, spelling: Spelling, out: &mut [u8; ROOM]) -> Option<usize> {
    let bytes = vectors::<V, N>(token, src)?;
    let (digits, _) = spelled(token, spelling);
    let space = token.splat(b' ');
    // A space that becomes `+` stops the class and is copied, with the bits flipped that tell the two apart.
    let mut escaped = stops;
    let mut copies = bytes;
    if spelling.plus {
        let mut spaces = bytes;
        for (lanes, copied) in spaces.iter_mut().zip(&mut copies) {
            *lanes = lanes.eq(space);
            *copied = copied.xor(lanes.and(token.splat(b' ' ^ b'+')));
        }
        escaped &= !V::masks(spaces);
    }
    let mut len = 0;
    let mut read = 0;
    for (bytes, copied) in bytes.into_iter().zip(copies) {
        let (high_digits, low_digits) = bytes.digits(digits);
        let (copied_front, copied_back) = copied.halves(high_digits);
        let (escape_front, escape_back) = low_digits.halves(token.splat(b'%'));
        for (copied, escape) in [(copied_front, escape_front), (copied_back, escape_back)] {
            // The last vector may end in its first half, and the second would then spell padding alone.
            if read >= src.len() {
                break;
            }
            let [mask, ..] = escaped.to_le_bytes();
            escaped >>= 8;
            read += 8;
            if let Some(room) = out.get_mut(len..) {
                len += spell(token, copied, escape, mask, room);
            }
        }
    }
    // The lanes past the input are zeros that were copied.
    Some(len.saturating_sub(read - src.len()))
}

/// Escapes the bytes of `src`, which fills `N` vectors, that `stops` marks, as `spelling` says, into `out`, and returns
/// the length of the output.
#[inline(always)]
pub(crate) fn escape_small<V: Expand, const N: usize, const ROOM: usize>(token: V, src: &[u8], stops: u64, spelling: Spelling, out: &mut [u8; ROOM]) -> usize {
    match escape_vectors::<V, N, ROOM>(token, src, stops, spelling, out) {
        Some(len) => len,
        None => escape_fewest(src, stops, spelling, out),
    }
}

/// Escapes the bytes of `src`, which fills `N` vectors, that `stops` marks, as `spelling` says, into a new string,
/// through a buffer of the room that [`escape_vectors`] needs.
#[cfg(feature = "alloc")]
#[inline(always)]
fn new_text<V: Expand, const N: usize, const ROOM: usize>(token: V, src: &[u8], stops: u64, spelling: Spelling) -> String {
    let mut out = [0u8; ROOM];
    let Some(len) = escape_vectors::<V, N, ROOM>(token, src, stops, spelling, &mut out) else {
        return new_fewest(src, stops, spelling);
    };
    text_of(new_short_vector(&out, len), spelling.high)
}

/// [`escape_small`] of fewer than four bytes, which fill no vector: each byte's output is stored as one four-byte word,
/// whose unused bytes the next one overwrites. Out of line, so that the loop costs the kernel no register.
#[inline(never)]
fn escape_fewest(src: &[u8], stops: u64, spelling: Spelling, out: &mut [u8]) -> usize {
    let words = spelling.words();
    let mut written = 0;
    for (at, &byte) in src.iter().enumerate() {
        #[expect(clippy::indexing_slicing, reason = "a byte indexes one of the 256 entries")]
        let escape = words[usize::from(byte)];
        let word = if stops >> at & 1 == 0 { u32::from(byte) | 1 << 24 } else { escape }.to_le_bytes();
        if let Some(slot) = out.get_mut(written..).and_then(<[u8]>::first_chunk_mut::<4>) {
            *slot = word;
        }
        let [.., len] = word;
        written += usize::from(len);
    }
    written
}

/// [`escape_fewest`] into a new string, with a buffer of its own, so that the call and its answer cost the kernel no
/// register.
#[cfg(feature = "alloc")]
#[cold]
#[inline(never)]
fn new_fewest(src: &[u8], stops: u64, spelling: Spelling) -> String {
    let mut out = [0u8; 16];
    let len = escape_fewest(src, stops, spelling, &mut out);
    text_of(new_vector(&out, len), spelling.high)
}

/// Escapes the bytes of `src`, at most sixteen, that `stops` marks, as `spelling` says, into a new string.
#[cfg(feature = "alloc")]
#[inline(always)]
pub(crate) fn escape_one<V: Expand>(token: V, src: &[u8], stops: u64, spelling: Spelling) -> String {
    new_text::<V, 1, { room_for(1) }>(token, src, stops, spelling)
}

/// Escapes the bytes of `src`, 17 to 63, that `stops` marks, as `spelling` says, into a new string.
#[cfg(feature = "alloc")]
#[inline(always)]
pub(crate) fn escape_more<V: Expand>(token: V, src: &[u8], stops: u64, spelling: Spelling) -> String {
    match src.len() {
        0..=32 => new_text::<V, 2, { room_for(2) }>(token, src, stops, spelling),
        33..=48 => new_text::<V, 3, { room_for(3) }>(token, src, stops, spelling),
        _ => new_text::<V, 4, { room_for(4) }>(token, src, stops, spelling),
    }
}
