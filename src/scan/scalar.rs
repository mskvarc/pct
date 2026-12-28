//! Byte-at-a-time and word-at-a-time forms of the scanners: the reference the vector backends are tested against, the
//! portable backend, the path for inputs too short for a vector, and the tail after the last whole vector.

#[cfg(feature = "alloc")]
use crate::scan::{owned::new_short_vector, room_for};
use crate::{
    hex,
    scan::{AsciiBits, Escapes, Filled, Finish, HighBytes, Room, SHORT, SMALL, ScanClass, SliceSink, Slot, Spelling, copy_into, mode::Mode},
};
#[cfg(feature = "alloc")]
use alloc::vec::Vec;
#[cfg(feature = "alloc")]
use core::mem::MaybeUninit;
use memchr::{memchr, memchr2};

/// Inputs up to this length are searched inline, sixteen bytes at a time, with no call; longer ones go to `memchr`,
/// whose wide loop then pays for its call. Entering `memchr` costs more than a few chunks: on x86-64 it took 10.4 ns
/// for 16 bytes where a vector compare took 3.8 ns (the x86 measurement of 2026-12-19), and URLs and their components
/// are mostly shorter than this.
const INLINE: usize = 160;

/// The positions in `chunk` of the bytes equal to `needle`, as one bit each, folded over every byte rather than
/// searched with an early exit so that it compiles to a vector compare and a mask.
#[expect(clippy::inline_always, reason = "the mask must stay in the loop of the search it serves")]
#[inline(always)]
fn matches(chunk: &[u8; 16], needle: u8) -> u16 {
    chunk.iter().enumerate().fold(0u16, |mask, (at, &byte)| mask | u16::from(byte == needle) << at)
}

/// The position of the first byte of `word` equal to `needle`, counted from its first byte in memory, among the bytes
/// that `valid` covers.
///
/// A byte equal to the needle is zero after the exclusive or, and subtracting one from each byte sets the top bit of a
/// zero byte where the byte's own top bit was clear. A borrow can also mark a byte above the first zero byte, but never
/// one below it, so the lowest mark is exact.
#[inline]
const fn first_in_word(word: u64, needle: u8, valid: u64) -> Option<usize> {
    const ONES: u64 = u64::from_le_bytes([1; 8]);
    let zeroed = word ^ (ONES * needle as u64);
    let marks = zeroed.wrapping_sub(ONES) & !zeroed & ONES << 7 & valid;
    if marks == 0 { None } else { Some(marks.trailing_zeros() as usize / 8) }
}

/// One bit for each byte of `word` equal to `needle`, bit `n` for byte `n` in memory, among the bytes `valid` covers.
///
/// A byte equal to the needle is zero after the exclusive or. Adding `0x7F` to the low seven bits of a byte sets its top
/// bit unless they are all zero, so with the byte's own top bit this marks exactly the nonzero bytes, with no carry
/// between bytes. The product then gathers the eight top bits into the top byte in order: bit `8n` of the marks lands on
/// bit `56 + n`, and no two of the products land on the same bit, so nothing carries.
#[inline]
const fn word_mask(word: u64, needle: u8, valid: u64) -> u32 {
    const ONES: u64 = u64::from_le_bytes([1; 8]);
    const LOW: u64 = u64::from_le_bytes([0x7F; 8]);
    let zeroed = word ^ (ONES * needle as u64);
    let equal = !(((zeroed & LOW) + LOW) | zeroed | LOW) & valid;
    ((equal >> 7).wrapping_mul(0x0102_0408_1020_4080) >> 56) as u32
}

/// One bit for each byte of `bytes`, shorter than [`SMALL`] bytes, that equals `needle`: a vector compare of each
/// sixteen-byte chunk and of the last sixteen bytes, which overlap the chunks, and two words that overlap below sixteen
/// bytes. The mask has a bit for each of 64 bytes, so the callers keep longer input away.
#[expect(
    clippy::inline_always,
    reason = "a hint is not enough: the short decoder calls it for one needle or two, and the call costs plain text more than the search"
)]
#[inline(always)]
fn marks(bytes: &[u8], needle: u8) -> u64 {
    let len = bytes.len();
    debug_assert!(len < SMALL, "a mask has a bit for each of {SMALL} bytes, not {len}");
    if let Some(last) = bytes.last_chunk::<16>() {
        let (chunks, _) = bytes.as_chunks::<16>();
        let whole = chunks
            .iter()
            .enumerate()
            .fold(0, |mask, (n, chunk)| mask | u64::from(matches(chunk, needle)) << (16 * n));
        whole | u64::from(matches(last, needle)) << (len - 16)
    } else if let (Some(first), Some(last)) = (bytes.first_chunk::<8>(), bytes.last_chunk::<8>()) {
        let of = |word: &[u8; 8]| u64::from(word_mask(u64::from_le_bytes(*word), needle, u64::MAX));
        of(first) | of(last) << (len - 8)
    } else if let (Some(first), Some(last)) = (bytes.first_chunk::<4>(), bytes.last_chunk::<4>()) {
        let of = |word: &[u8; 4]| u64::from(word_mask(u64::from(u32::from_le_bytes(*word)), needle, u64::from(u32::MAX)));
        of(first) | of(last) << (len - 4)
    } else {
        bytes.iter().enumerate().fold(0, |mask, (at, &byte)| mask | u64::from(byte == needle) << at)
    }
}

/// Checks the escapes of `bytes`, shorter than [`SMALL`] bytes. The error is the position of the first `%` not followed
/// by two hex digits.
///
/// Every `%` is found at once as a mask, and they are checked in order; a digit of a valid escape is never a `%`, so
/// each `%` starts an escape or is the fault.
#[inline]
pub(crate) fn validate_short(bytes: &[u8]) -> Result<(), usize> {
    let mut found = marks(bytes, b'%');
    while found != 0 {
        let at = found.trailing_zeros() as usize;
        if hex::escape_at(bytes, at).is_none() {
            return Err(at);
        }
        found &= found - 1;
    }
    Ok(())
}

/// The position of the first `needle` of `bytes`, shorter than sixteen bytes: two words that overlap, of eight bytes or
/// of four, so that no byte is read twice in a loop and no byte past the end is read.
#[inline]
fn find_short(bytes: &[u8], needle: u8) -> Option<usize> {
    // The words and the bytes of them that hold input: the top four bytes of a word of four are not searched.
    let (first, last, width, valid) = if let (Some(first), Some(last)) = (bytes.first_chunk::<8>(), bytes.last_chunk::<8>()) {
        (u64::from_le_bytes(*first), u64::from_le_bytes(*last), 8, u64::MAX)
    } else if let (Some(first), Some(last)) = (bytes.first_chunk::<4>(), bytes.last_chunk::<4>()) {
        (
            u64::from(u32::from_le_bytes(*first)),
            u64::from(u32::from_le_bytes(*last)),
            4,
            u64::from(u32::MAX),
        )
    } else {
        return bytes.iter().position(|&byte| byte == needle);
    };
    match first_in_word(first, needle, valid) {
        Some(at) => Some(at),
        None => first_in_word(last, needle, valid).map(|at| bytes.len() - width + at),
    }
}

/// The position of the first `needle` of `bytes`: an input of up to [`INLINE`] bytes inline, sixteen at a time with
/// the last chunk overlapping the one before, or as two words below sixteen bytes, and a longer one by `memchr`.
#[expect(clippy::inline_always, reason = "each search inlines with its own needle, as `memchr` would not")]
#[inline(always)]
fn find_with(bytes: &[u8], needle: u8) -> Option<usize> {
    if bytes.len() > INLINE {
        return memchr(needle, bytes);
    }
    let (chunks, rest) = bytes.as_chunks::<16>();
    for (n, chunk) in chunks.iter().enumerate() {
        let found = matches(chunk, needle);
        if found != 0 {
            return Some(n * 16 + found.trailing_zeros() as usize);
        }
    }
    if rest.is_empty() {
        return None;
    }
    match bytes.last_chunk::<16>() {
        // The bytes already searched are shifted out of the mask.
        Some(last) => {
            let found = matches(last, needle) >> (16 - rest.len());
            (found != 0).then(|| bytes.len() - rest.len() + found.trailing_zeros() as usize)
        }
        None => find_short(rest, needle),
    }
}

/// The position of the first `%` of `bytes`.
#[inline]
pub(crate) fn find_percent(bytes: &[u8]) -> Option<usize> {
    find_with(bytes, b'%')
}

/// The position of the first `needle` of `bytes`.
#[cfg(any(feature = "alloc", test))]
#[inline]
pub(crate) fn find_byte(bytes: &[u8], needle: u8) -> Option<usize> {
    find_with(bytes, needle)
}

/// The position of the first byte of `hay` that `class` does not pass, or the length of `hay`.
pub(crate) fn find_stop(hay: &[u8], class: &ScanClass) -> usize {
    hay.iter().position(|&byte| !class.passes(byte)).unwrap_or(hay.len())
}

/// The bytes of `src`, fewer than 64, that the class of the ASCII bytes `ascii` and the treatment `high` of non-ASCII
/// bytes does not pass, as one bit each from bit 0 on: for so few that they fill no vector. A test of each byte alone
/// answers for input without any, by far the most, before a mask is worth its steps.
#[inline]
pub(crate) fn stops_of_few(src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    if src.iter().all(|&byte| ascii.passes(byte, high)) {
        return 0;
    }
    src.iter()
        .enumerate()
        .fold(0, |stops, (at, &byte)| stops | u64::from(!ascii.passes(byte, high)) << at)
}

/// The position of the first byte of `hay` that `class` does not pass, or the length of `hay`, a word at a time.
///
/// No word-wide test checks membership in an arbitrary set cheaply, so each eight-byte word ANDs eight bitmap lookups
/// with one branch, and the position is found byte by byte only in the word that fails. The portable backend and the
/// x86 SSE2 level scan with it, and the vector class scan takes input shorter than one vector to it; longer input ends
/// with a vector that overlaps the last whole one.
pub(crate) fn find_stop_words(hay: &[u8], class: &ScanClass) -> usize {
    let (words, _) = hay.as_chunks::<8>();
    let start = words
        .iter()
        .position(|word| !word.iter().fold(true, |all, &byte| all & class.passes(byte)))
        .unwrap_or(words.len())
        * 8;
    start + find_stop(hay.get(start..).unwrap_or_default(), class)
}

/// The number of bytes of `hay` that `class` does not pass.
pub(crate) fn count_stops(hay: &[u8], class: &ScanClass) -> usize {
    hay.iter().filter(|&&byte| !class.passes(byte)).count()
}

/// Escapes `src` into `room` a byte at a time, as `escapes` says, and returns how many bytes it read and wrote.
///
/// Each byte's output is stored as one four-byte word whose top byte is overwritten by the next, so a byte costs the
/// same whether it is copied or escaped and `room` needs one byte past the output; after eight bytes that all stayed,
/// the next eight that all stay go as one store. The loop stops when `room` has no place for a word.
pub(crate) fn encode(src: &[u8], escapes: &Escapes, room: &mut Room<'_>) -> (usize, usize) {
    let class = escapes.class();
    let mut read = 0;
    let mut written = 0;
    // Whether the last eight bytes needed no escape: then the next eight are first tested whole, and stored as one word
    // when they pass, which saves the per-byte work where escapes are sparse and costs nothing where they are dense.
    let mut probe = true;
    let (words, tail) = src.as_chunks::<8>();
    for word in words {
        if probe && word.iter().fold(true, |all, &byte| all & class.passes(byte)) && room.word(written, word) {
            written += 8;
            read += 8;
            continue;
        }
        let (done, wrote) = encode_bytes(word, escapes, &mut room.past(written));
        read += done;
        written += wrote;
        if done < word.len() {
            return (read, written);
        }
        probe = wrote == word.len();
    }
    let (done, wrote) = encode_bytes(tail, escapes, &mut room.past(written));
    (read + done, written + wrote)
}

/// Escapes the bytes of `src`, shorter than [`SMALL`] bytes, that the class of the ASCII bytes `ascii` does not pass, as
/// `spelling` says, into `out`, and returns the length of the output: each byte is tested as it is written, in one pass.
pub(crate) fn escape_small<const ROOM: usize>(src: &[u8], ascii: AsciiBits, spelling: Spelling, mut out: Slot<'_, ROOM>) -> usize {
    let (_, written) = encode_bytes(src, &Escapes::from_short(ascii, spelling), &mut out.room());
    written
}

/// [`escape_small`] into a new vector, through a buffer whose size the length picks.
#[cfg(feature = "alloc")]
pub(crate) fn escape_to_vec(src: &[u8], ascii: AsciiBits, spelling: Spelling) -> Vec<u8> {
    if src.len() <= 16 {
        escape_through::<{ room_for(1) }>(src, ascii, spelling)
    } else {
        escape_through::<{ room_for(4) }>(src, ascii, spelling)
    }
}

/// [`escape_to_vec`] through a buffer of `ROOM` bytes.
#[cfg(feature = "alloc")]
fn escape_through<const ROOM: usize>(src: &[u8], ascii: AsciiBits, spelling: Spelling) -> Vec<u8> {
    let mut out = [MaybeUninit::uninit(); ROOM];
    let len = escape_small(src, ascii, spelling, Slot::of(&mut out));
    #[expect(unsafe_code, reason = "the escaping says how many bytes it wrote")]
    // SAFETY: the escaping wrote the first `len` bytes of `out`.
    let output = unsafe { new_short_vector(&out, len) };
    output
}

/// Escapes `src` into `room` a byte at a time, each byte's output stored as one four-byte word, until `room` has no
/// place for a word; returns how many bytes it read and wrote.
#[expect(clippy::inline_always, reason = "the byte loop runs inside the word loop of the encoder")]
#[inline(always)]
fn encode_bytes(src: &[u8], escapes: &Escapes, room: &mut Room<'_>) -> (usize, usize) {
    let mut written = 0;
    for (read, &byte) in src.iter().enumerate() {
        let word = escapes.word(byte).to_le_bytes();
        if !room.word(written, &word) {
            return (read, written);
        }
        let [.., len] = word;
        written += usize::from(len);
    }
    (src.len(), written)
}

/// Checks the escapes of `bytes`. The error is the position of the first `%` not followed by two hex digits.
pub(crate) fn validate(bytes: &[u8]) -> Result<(), usize> {
    let mut at = 0;
    while let Some(found) = bytes.get(at..).and_then(find_percent) {
        let percent = at + found;
        if hex::escape_at(bytes, percent).is_none() {
            return Err(percent);
        }
        at = percent + 3;
    }
    Ok(())
}

/// The first byte of `bytes` a decoder in mode `M` stops at: a `%`, or in a mode whose `+` becomes a space a `%` or a
/// `+`.
#[inline]
pub(crate) fn find_escape_start<M: Mode>(bytes: &[u8]) -> Option<usize> {
    if M::PLUS { memchr2(b'%', b'+', bytes) } else { find_percent(bytes) }
}

/// The position of the first byte of `bytes` that decoding in mode `M` changes, or that a strict mode checks: a `%`, in
/// a lenient mode only one that starts an escape, and a `+` that becomes a space.
#[inline]
pub(crate) fn first_change<M: Mode>(bytes: &[u8]) -> Option<usize> {
    if M::STRICT || !M::CHECKS {
        return find_percent(bytes);
    }
    let mut at = 0;
    while let Some(rest) = bytes.get(at..) {
        at += find_escape_start::<M>(rest)?;
        if M::PLUS && bytes.get(at) == Some(&b'+') || hex::escape_at(bytes, at).is_some() {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// Decodes `src` into `room` as the mode `M` says, by runs between the bytes it stops at. A strict mode checks the
/// whole of `src` first and writes nothing for input with a fault.
pub(crate) fn decode<M: Mode>(src: &[u8], room: &mut Room<'_>) -> Filled {
    if M::STRICT
        && let Err(fault) = validate(src)
    {
        return Ok(Err(fault));
    }
    let mut out = SliceSink::over(room.past(0));
    let mut at = 0;
    while let Some(rest) = src.get(at..).filter(|rest| !rest.is_empty()) {
        // Escapes are often next to each other, and a search costs more than the first few bytes do one at a time.
        let run = match rest.iter().take(8).position(|&byte| byte == b'%' || M::PLUS && byte == b'+') {
            Some(run) => run,
            None => rest.get(8..).and_then(find_escape_start::<M>).map_or(rest.len(), |found| 8 + found),
        };
        out.put(rest.get(..run).unwrap_or_default())?;
        at += run;
        let Some(&stop) = src.get(at) else {
            break;
        };
        let (octet, read) = if M::PLUS && stop == b'+' {
            (b' ', 1)
        } else if M::AS_VALID {
            // Only input that breaks the precondition of the mode that checks nothing has a `%` without two digits here.
            let Some(&[_, hi, lo]) = src.get(at..at + 3) else {
                break;
            };
            (hex::decode_valid(hi, lo), 3)
        } else {
            hex::escape_at(src, at).map_or((b'%', 1), |octet| (octet, 3))
        };
        out.push(octet)?;
        at += read;
    }
    Ok(Ok(out.len()))
}

/// Decodes the input of `finish`, shorter than [`SMALL`] bytes, in mode `M` on the stack, from one mask of all the
/// bytes that may change: every `%`, and every `+` where it becomes a space.
#[inline]
pub(crate) fn decode_small<M: Mode, F: Finish>(finish: F) -> F::Answer {
    let src = finish.src();
    let found = marks(src, b'%') | if M::PLUS { marks(src, b'+') } else { 0 };
    if found == 0 {
        return finish.unchanged();
    }
    // The buffer has the size its length needs, so that short input does not pay for zeroing the room of longer input.
    if src.len() < SHORT {
        decode_marked::<M, F, 40>(finish, found)
    } else {
        decode_marked::<M, F, 72>(finish, found)
    }
}

/// [`decode_small`] of input whose bytes that may change are the bits of `found`, in a buffer of `ROOM` bytes, eight
/// more at least than the input has.
///
/// The runs between changes are copied as words. A run of up to eight bytes goes as one word of eight, whose bytes past
/// the run are output yet to come or past its end, where they are dropped.
#[inline]
fn decode_marked<M: Mode, F: Finish, const ROOM: usize>(finish: F, mut found: u64) -> F::Answer {
    let src = finish.src();
    let mut out = [0u8; ROOM];
    let mut len = 0;
    let mut at = 0;
    while found != 0 {
        let stop = found.trailing_zeros() as usize;
        found &= found - 1;
        let (octet, end) = if M::PLUS && src.get(stop) == Some(&b'+') {
            (b' ', stop + 1)
        } else if M::CHECKS {
            match hex::escape_at(src, stop) {
                Some(octet) => (octet, stop + 3),
                None if M::STRICT => return finish.fault(stop),
                // It stays, in the run that ends at the next change.
                None => continue,
            }
        } else if let Some(&[_, hi, lo]) = src.get(stop..stop + 3) {
            (hex::decode_valid(hi, lo), stop + 3)
        } else {
            // Only input that breaks the precondition of the mode that checks nothing has a `%` without two digits.
            break;
        };
        let run = src.get(at..stop).unwrap_or_default();
        match (
            src.get(at..).and_then(<[u8]>::first_chunk::<8>),
            out.get_mut(len..).and_then(<[u8]>::first_chunk_mut::<8>),
        ) {
            (Some(word), Some(slot)) if run.len() <= 8 => {
                *slot = *word;
                len += run.len();
            }
            _ => len = copy_into(&mut out, len, run),
        }
        if let Some(slot) = out.get_mut(len) {
            *slot = octet;
            len += 1;
        }
        at = end;
    }
    if at == 0 {
        return finish.unchanged();
    }
    let len = copy_into(&mut out, len, src.get(at..).unwrap_or_default());
    finish.output(&out, len)
}
