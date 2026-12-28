//! Escaping at the SSE2 level: each escape by itself, and what comes after it by copies of a fixed length.
#![expect(clippy::inline_always, reason = "the kernels must inline into the function compiled with SSE2")]

#[cfg(feature = "alloc")]
use crate::scan::{owned::new_short_vector, simd::encoder::new_fewest};
use crate::{
    HexCase,
    scan::{
        Escapes,
        Room,
        Slot,
        Spelling,
        room_for,
        scalar,
        simd::{
            encoder::escape_fewest,
            load::two_words,
            vector::Vector,
            x86::{
                baseline::{
                    BLOCK,
                    class::{Tested, stops_small},
                    copy,
                    copy_piece,
                    one_word,
                },
                vector::{Baseline, Sse},
            },
        },
        written,
    },
};
#[cfg(feature = "alloc")]
use alloc::vec::Vec;
use core::mem::MaybeUninit;

/// The room for the output of a block: three bytes for each of its bytes, and the last copy past them.
const BLOCK_ROOM: usize = 4 * BLOCK;

/// Writes `word`, an escape and its length in the top byte, to `to`.
///
/// # Safety
///
/// Four bytes from `to` on are writable.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
const unsafe fn put(word: u32, to: *mut u8) {
    // SAFETY: the caller has four writable bytes, and the write needs no alignment.
    unsafe {
        to.cast::<u32>().write_unaligned(word.to_le());
    }
}

/// What the byte at `at` becomes when it is escaped, with the length in the top byte.
///
/// # Safety
///
/// The byte is readable.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that reads through a pointer")]
unsafe fn escape_of(words: &[u32; 256], at: *const u8) -> u32 {
    // SAFETY: the caller says that it is.
    let byte = unsafe { *at };
    #[expect(clippy::indexing_slicing, reason = "a byte indexes one of the 256 entries")]
    words[usize::from(byte)]
}

/// Escapes the bytes that `stops`, not 0, marks among those from `bytes` on, and returns by how much the output is
/// longer than the input. After each escape `NEAR` bytes follow it, and `FAR` where the next is further on and after
/// the last, so those before the first have to be in `out` already.
///
/// # Safety
///
/// `FAR` bytes after the last byte that `stops` marks are readable, and as many are writable after the output of that
/// byte. `NEAR` is `FAR` at most.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that reads and writes through pointers")]
unsafe fn escape_each<const NEAR: usize, const FAR: usize>(bytes: *const u8, mut stops: u64, words: &[u32; 256], out: *mut u8) -> usize {
    let mut longer = 0;
    let mut at = stops.trailing_zeros() as usize;
    loop {
        stops &= stops.wrapping_sub(1);
        // SAFETY: `stops` marks readable bytes.
        let from = unsafe { bytes.add(at) };
        // SAFETY: the output of the byte starts here, which is writable.
        let to = unsafe { out.add(at + longer) };
        // SAFETY: as above.
        let word = unsafe { escape_of(words, from) };
        // SAFETY: the output of the byte is writable, and `FAR` bytes after it.
        unsafe {
            put(word, to);
        }
        let width = (word >> 24) as usize;
        let next = stops.trailing_zeros() as usize;
        if NEAR == FAR || next > at + 1 + NEAR {
            // SAFETY: the caller says that as many bytes are readable after this one, and writable after its output.
            unsafe {
                copy::<FAR>(from.add(1), to.add(width));
            }
        } else {
            // SAFETY: as above, and `NEAR` is no more.
            unsafe {
                copy::<NEAR>(from.add(1), to.add(width));
            }
        }
        longer += width - 1;
        if stops == 0 {
            return longer;
        }
        at = next;
    }
}

/// Escapes the block at `bytes`, of which `stops` marks the bytes to escape, into `out`, and returns the length of the
/// output.
///
/// # Safety
///
/// Two blocks are readable from `bytes` on, and [`BLOCK_ROOM`] bytes are writable from `out` on.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that reads and writes through pointers")]
unsafe fn escape_block(token: Sse<Baseline>, bytes: *const u8, stops: u64, spelling: Spelling, words: &[u32; 256], out: *mut u8) -> usize {
    /// Up to this many escapes in a block, each is followed by a copy of the block.
    const SPARSE: u32 = 6;
    /// From this many on, sixteens in which every byte is escaped are likely.
    const DENSE: u32 = 44;
    let count = stops.count_ones();
    if count < DENSE {
        // SAFETY: the caller has two blocks to read and the room to write.
        unsafe {
            copy::<BLOCK>(bytes, out);
        }
        if stops == 0 {
            return BLOCK;
        }
        // The last byte of the block has a block after it, and three bytes of output for each byte of the block leave a
        // block of the room.
        return BLOCK
            + if count <= SPARSE {
                // SAFETY: as said above.
                unsafe { escape_each::<BLOCK, BLOCK>(bytes, stops, words, out) }
            } else {
                // SAFETY: as said above.
                unsafe { escape_each::<16, BLOCK>(bytes, stops, words, out) }
            };
    }
    let mut len = 0;
    for n in 0..BLOCK / 16 {
        // SAFETY: within the block.
        let from = unsafe { bytes.add(16 * n) };
        // SAFETY: the bytes before gave three bytes each at most.
        let to = unsafe { out.add(len) };
        let stops = stops >> (16 * n) & 0xFFFF;
        if stops == 0xFFFF && !spelling.plus {
            // SAFETY: sixteen bytes are readable and initialised.
            let sixteen = unsafe { &*from.cast::<[u8; 16]>() };
            // SAFETY: 50 bytes are writable.
            unsafe {
                token.load(sixteen).spell_all(spelling.case, [0, 12, 24, 36], to);
            }
            len += 48;
            continue;
        }
        // SAFETY: as above.
        unsafe {
            copy::<16>(from, to);
        }
        len += 16;
        if stops != 0 {
            // SAFETY: sixteen bytes and as many after them are readable, and the room has a block past the output.
            len += unsafe { escape_each::<16, 16>(from, stops, words, to) };
        }
    }
    len
}

/// Escapes `src`, 32 bytes or more, into `room` as `escapes` says, and returns how many bytes it read and wrote: the
/// whole of `src`, or what the room holds. With `fits` the blocks ask for no room.
///
/// # Safety
///
/// `fits` is false, or the output of `src` fits `room`.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
pub(crate) unsafe fn encode(token: Sse<Baseline>, src: &[u8], escapes: &Escapes, room: &mut Room<'_>, fits: bool) -> (usize, usize) {
    let (class, spelling) = (Tested::new(token, escapes.class(), src.len()), escapes.short().1);
    let words = spelling.words();
    let end = if fits { usize::MAX } else { room.len() };
    // From here on the room is written through this pointer alone, until the last use of it.
    let start = room.start();
    let mut len = 0;
    let mut rest = src;
    // A block reads the one after it, and with that its stores stay within the output, or within the room asked for.
    while let (Some(two), true) = (rest.first_chunk::<{ 2 * BLOCK }>(), end - len >= BLOCK_ROOM) {
        let Some((block, after)) = rest.split_first_chunk::<BLOCK>() else {
            break;
        };
        let stops = class.stops(token, block);
        // SAFETY: two blocks are readable. When the room was asked for, it is there; otherwise the output fits, that of
        // the block after this one with 64 bytes at least, and no store goes further past the output of this one.
        len += unsafe { escape_block(token, two.as_ptr(), stops, spelling, words, start.add(len)) };
        rest = after;
    }
    // What is left goes through a buffer.
    while !rest.is_empty() {
        let mut out = [MaybeUninit::uninit(); TAIL_ROOM];
        let (read, spelled) = if let (Some(two), Some((block, _))) = (rest.first_chunk::<{ 2 * BLOCK }>(), rest.split_first_chunk::<BLOCK>()) {
            let stops = class.stops(token, block);
            // SAFETY: two blocks are readable, and the buffer has the room of one.
            (BLOCK, unsafe {
                escape_block(token, two.as_ptr(), stops, spelling, words, out.as_mut_ptr().cast())
            })
        } else {
            (rest.len(), escape_tail(token, rest, &class, escapes, &mut out))
        };
        // SAFETY: the escaping wrote that many bytes.
        let output = unsafe { written(&out, spelled) };
        let Some(end) = room.copy(len, output) else {
            let (read, wrote) = scalar::encode(rest, escapes, &mut room.past(len));
            return (src.len() - rest.len() + read, len + wrote);
        };
        len = end;
        rest = rest.get(read..).unwrap_or_default();
    }
    (src.len(), len)
}

/// The room for what [`escape_tail`] writes: the output of a block, and the room of the four sixteens of what follows
/// it.
const TAIL_ROOM: usize = 3 * BLOCK + room_for(4);

/// Escapes `src`, shorter than two blocks, into `out`, and returns the length of the output.
#[inline(always)]
fn escape_tail(token: Sse<Baseline>, src: &[u8], class: &Tested<'_>, escapes: &Escapes, out: &mut [MaybeUninit<u8>; TAIL_ROOM]) -> usize {
    let (ascii, spelling) = escapes.short();
    let mut len = 0;
    let mut rest = src;
    if let (Some((first, after)), Some(last)) = (src.split_first_chunk::<BLOCK>(), src.last_chunk::<BLOCK>())
        && after.len() < BLOCK
    {
        let stops = class.stops(token, first);
        // The input by two copies that overlap, with room for a copy of a block from any byte of the first one on.
        let mut bytes = [MaybeUninit::<u8>::uninit(); 2 * BLOCK];
        let bytes = bytes.as_mut_ptr().cast::<u8>();
        #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
        // SAFETY: the buffer has two blocks.
        unsafe {
            copy::<BLOCK>(first.as_ptr(), bytes);
        }
        #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
        // SAFETY: the input is shorter than two blocks, so its last one ends within the buffer.
        unsafe {
            copy::<BLOCK>(last.as_ptr(), bytes.add(after.len()));
        }
        #[expect(unsafe_code, reason = "a kernel that reads and writes through pointers")]
        // SAFETY: the first block of the buffer is initialised, another one after it may be copied, and the room is
        // more than that of a block.
        let spelled = unsafe { escape_block(token, bytes, stops, spelling, spelling.words(), out.as_mut_ptr().cast()) };
        len = spelled;
        rest = after;
    }
    let mut room = Room::buffer(out);
    let mut room = room.past(len);
    let Some(slot) = room.slot::<{ room_for(4) }>() else {
        return len;
    };
    let stops = stops_small(token, rest, ascii, spelling.high);
    if stops == 0 {
        return room.copy(0, rest).map_or(len, |end| len + end);
    }
    len + match rest.len() {
        0..=16 => escape_small::<16, { room_for(4) }>(token, rest, stops, spelling, slot),
        17..=32 => escape_small::<32, { room_for(4) }>(token, rest, stops, spelling, slot),
        _ => escape_small::<64, { room_for(4) }>(token, rest, stops, spelling, slot),
    }
}

/// Escapes the bytes of `src`, at most `COPY` of them and fewer than 64, that `stops` marks, as `spelling` says, into
/// `out`, and returns the length of the output. `ROOM` is that of `COPY / 16` sixteens.
#[inline(always)]
pub(crate) fn escape_small<const COPY: usize, const ROOM: usize>(
    token: Sse<Baseline>,
    src: &[u8],
    stops: u64,
    spelling: Spelling,
    mut out: Slot<'_, ROOM>,
) -> usize {
    const { assert!(COPY <= BLOCK && COPY.is_multiple_of(16), "a copy may start at any byte of a block") };
    let len = src.len();
    if len < 4 || len > COPY || len >= 64 || ROOM < 3 * COPY + 8 {
        return escape_fewest(src, stops, spelling, out.room());
    }
    // Only the bytes of the input are read and written below, whatever the caller marks.
    let all = (1 << len) - 1;
    let stops = stops & all;
    if stops == all && !spelling.plus {
        #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
        // SAFETY: the input fills the sixteens, whose room it is.
        unsafe {
            escape_all(token, src, spelling.case, out.start());
        }
        return 3 * len;
    }
    if COPY == 16
        && let Some(word) = one_word(src)
    {
        #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
        // SAFETY: the word has at most eight bytes, `stops` marks bytes of the input alone, and the room is 56 bytes.
        let longer = unsafe { escape_word(word, stops, spelling.words(), out.start()) };
        return len + longer;
    }
    // The input, with zeros behind it for a copy of its size from its last byte on. They get into the room past the
    // output, and that may be a caller's slice, so they have to be initialised.
    let mut bytes = [0u8; 2 * BLOCK];
    let (bytes, out) = (bytes.as_mut_ptr(), out.start());
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    // SAFETY: both have more room than the input has bytes.
    unsafe {
        copy_twice(src, bytes, out);
    }
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    // SAFETY: `COPY` bytes after each of the first `COPY` are within the buffer, which is initialised, and the room is
    // that of `COPY` bytes.
    let longer = unsafe { escape_each_within::<COPY>(bytes, len, stops, spelling.words(), out) };
    len + longer
}

/// [`escape_each`] for the bytes of `word`, at most eight, which stay in a register, and no bytes in `out` yet.
///
/// # Safety
///
/// `stops` marks none of the bits from the eighth on, and 32 bytes from `out` on are writable.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
unsafe fn escape_word(word: u64, mut stops: u64, words: &[u32; 256], out: *mut u8) -> usize {
    /// Writes the eight bytes of `word` to `to`.
    ///
    /// # Safety
    ///
    /// Eight bytes from `to` on are writable.
    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    const unsafe fn put_eight(word: u64, to: *mut u8) {
        // SAFETY: the caller has eight writable bytes, and the write needs no alignment.
        unsafe {
            to.cast::<u64>().write_unaligned(word.to_le());
        }
    }
    // SAFETY: 32 bytes are writable.
    unsafe {
        put_eight(word, out);
    }
    let mut longer = 0;
    while stops != 0 {
        let at = (stops.trailing_zeros() & 7) as usize;
        stops &= stops - 1;
        let [byte, ..] = (word >> (8 * at)).to_le_bytes();
        #[expect(clippy::indexing_slicing, reason = "a byte indexes one of the 256 entries")]
        let escape = words[usize::from(byte)];
        // SAFETY: at most seven bytes come before this one and gave three bytes each at most, so eleven bytes from here
        // on are writable.
        let to = unsafe { out.add(at + longer) };
        // SAFETY: as above.
        unsafe {
            put(escape, to);
        }
        let width = (escape >> 24) as usize;
        // SAFETY: as above.
        unsafe {
            put_eight(word >> (8 * at) >> 8, to.add(width));
        }
        longer += width - 1;
    }
    longer
}

/// Writes `src`, 4 to 63 bytes, to `first` and to `second`, by copies that overlap.
///
/// # Safety
///
/// As many bytes as `src` has are writable from both on.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
unsafe fn copy_twice(src: &[u8], first: *mut u8, second: *mut u8) {
    /// Writes the `K` bytes of `piece` to `at` in both.
    ///
    /// # Safety
    ///
    /// `K` bytes from `at` on are writable in both.
    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn both<const K: usize>(piece: &[u8; K], at: usize, first: *mut u8, second: *mut u8) {
        // SAFETY: the caller says that the bytes are writable.
        unsafe {
            copy_piece::<K>(piece.as_ptr(), first.add(at));
        }
        // SAFETY: as above.
        unsafe {
            copy_piece::<K>(piece.as_ptr(), second.add(at));
        }
    }
    let len = src.len();
    if let Some(last) = src.last_chunk::<16>() {
        for (n, chunk) in src.as_chunks::<16>().0.iter().take(3).enumerate() {
            // SAFETY: the chunk is a part of `src`, which both have room for.
            unsafe {
                both(chunk, 16 * n, first, second);
            }
        }
        // SAFETY: as above.
        unsafe {
            both(last, len - 16, first, second);
        }
    } else if let (Some(start), Some(last)) = (src.first_chunk::<8>(), src.last_chunk::<8>()) {
        // SAFETY: as above.
        unsafe {
            both(start, 0, first, second);
        }
        // SAFETY: as above.
        unsafe {
            both(last, len - 8, first, second);
        }
    } else if let (Some(start), Some(last)) = (src.first_chunk::<4>(), src.last_chunk::<4>()) {
        // SAFETY: as above.
        unsafe {
            both(start, 0, first, second);
        }
        // SAFETY: as above.
        unsafe {
            both(last, len - 4, first, second);
        }
    }
}

/// [`escape_each`] for the `len` bytes at `bytes` and the room of the sixteens that they fill, which `COPY` bytes after
/// an output may leave: from there on every byte goes by itself.
///
/// # Safety
///
/// `len` is `COPY` at most, twice `COPY` bytes from `bytes` on are initialised, since the copies take those after the
/// input to `out` too, and `3 * COPY + 8` bytes are writable from `out` on.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that reads and writes through pointers")]
unsafe fn escape_each_within<const COPY: usize>(bytes: *const u8, len: usize, mut stops: u64, words: &[u32; 256], out: *mut u8) -> usize {
    let mut longer = 0;
    while stops != 0 {
        let at = stops.trailing_zeros() as usize;
        // SAFETY: a stop is one of the bytes.
        let from = unsafe { bytes.add(at) };
        // SAFETY: the bytes before gave three each at most, so this is within the room.
        let to = unsafe { out.add(at + longer) };
        if at + longer > 2 * COPY + 5 {
            // SAFETY: the bytes from here on are initialised, and have room for three bytes each and eight more.
            return longer + unsafe { escape_bytes(from, len - at, stops >> at, words, to) } - (len - at);
        }
        stops &= stops - 1;
        // SAFETY: the byte is initialised.
        let word = unsafe { escape_of(words, from) };
        // SAFETY: `COPY + 3` bytes are writable from here on, as was asked.
        unsafe {
            put(word, to);
        }
        let width = (word >> 24) as usize;
        // SAFETY: as above, and `COPY` bytes after one of the first `COPY` are initialised.
        unsafe {
            copy::<COPY>(from.add(1), to.add(width));
        }
        longer += width - 1;
    }
    longer
}

/// Escapes the `len` bytes at `bytes` that `stops` marks into `out`, a byte at a time, and returns the length of the
/// output.
///
/// # Safety
///
/// The bytes are readable, and three bytes for each and one more are writable from `out` on.
#[inline(never)]
#[expect(unsafe_code, reason = "a kernel that reads and writes through pointers")]
unsafe fn escape_bytes(bytes: *const u8, len: usize, stops: u64, words: &[u32; 256], out: *mut u8) -> usize {
    let mut written = 0;
    for at in 0..len {
        // SAFETY: one of the bytes.
        let from = unsafe { bytes.add(at) };
        // SAFETY: as above.
        let byte = unsafe { *from };
        // SAFETY: as above.
        let escape = unsafe { escape_of(words, from) };
        let word = if stops >> at & 1 == 0 { u32::from(byte) | 1 << 24 } else { escape };
        // SAFETY: the bytes before gave three each at most, so three bytes and one more are writable from here on.
        unsafe {
            put(word, out.add(written));
        }
        written += (word >> 24) as usize;
    }
    written
}

/// Escapes every byte of `src`, 4 to 63 of them, into `out`.
///
/// # Safety
///
/// Three bytes for each byte of `src` and two more are writable from `out` on.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
unsafe fn escape_all(token: Sse<Baseline>, src: &[u8], case: HexCase, out: *mut u8) {
    let len = src.len();
    if let Some(last) = src.last_chunk::<16>() {
        for (n, chunk) in src.as_chunks::<16>().0.iter().take(3).enumerate() {
            // SAFETY: the output of the chunk lies within that of `src`.
            unsafe {
                token.load(chunk).spell_all(case, [0, 12, 24, 36], out.add(48 * n));
            }
        }
        // SAFETY: as above.
        unsafe {
            token.load(last).spell_all(case, [0, 12, 24, 36], out.add(3 * (len - 16)));
        }
    } else if let Some((lanes, half)) = two_words(token, src) {
        // The fours of the lanes in the places of the bytes that they were read from.
        let last = 3 * (len - half);
        let places = if half == 8 { [0, 12, last, last + 12] } else { [0, last, 0, last] };
        // SAFETY: as above.
        unsafe {
            lanes.spell_all(case, places, out);
        }
    }
}

/// Escapes the bytes of `src`, shorter than 64 bytes, that `stops` marks, as `spelling` says, into a new vector.
#[cfg(feature = "alloc")]
#[inline(always)]
pub(crate) fn escape_to_vec(token: Sse<Baseline>, src: &[u8], stops: u64, spelling: Spelling) -> Vec<u8> {
    match src.len() {
        0..4 => new_fewest(src, stops, spelling),
        4..=16 => new_text::<16, { room_for(1) }>(token, src, stops, spelling),
        17..=32 => new_text::<32, { room_for(2) }>(token, src, stops, spelling),
        33..=48 => new_text::<48, { room_for(3) }>(token, src, stops, spelling),
        _ => new_text::<64, { room_for(4) }>(token, src, stops, spelling),
    }
}

/// [`escape_to_vec`] through a buffer of `ROOM` bytes for input of at most `COPY`.
#[cfg(feature = "alloc")]
#[inline(always)]
fn new_text<const COPY: usize, const ROOM: usize>(token: Sse<Baseline>, src: &[u8], stops: u64, spelling: Spelling) -> Vec<u8> {
    let mut out = [MaybeUninit::uninit(); ROOM];
    let len = escape_small::<COPY, ROOM>(token, src, stops, spelling, Slot::of(&mut out));
    #[expect(unsafe_code, reason = "a kernel says how many bytes it wrote")]
    // SAFETY: the kernel wrote the first `len` bytes of `out`.
    let output = unsafe { new_short_vector(&out, len) };
    output
}
