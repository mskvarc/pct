//! Decoding at the SSE2 level: the escapes of a block as one mask, each decoded by itself, and what comes after it by
//! copies of a fixed length.
#![expect(clippy::inline_always, reason = "the kernels must inline into the function compiled with SSE2")]

use crate::{
    hex,
    scan::{
        Filled,
        NoRoom,
        Room,
        copy_into,
        finish::InPlace,
        mode::Mode,
        scalar,
        simd::{
            decoder::Stored,
            load::two_words,
            vector::Vector,
            x86::{
                baseline::{BLOCK, copy, one_word},
                vector::{Baseline, Sse},
            },
        },
        written,
    },
};
use core::{marker::PhantomData, mem::MaybeUninit};

/// The vector of this level.
type Lanes = Sse<Baseline>;

/// Up to this many escapes in a block, each is followed by a copy of a block, and with more by a shorter one where the
/// next is near: then few are far, and a branch that asks is predicted.
const SPARSE: u32 = 5;

/// What the bytes of an input of up to 64 of them are, as one bit each.
#[derive(Clone, Copy, Default)]
struct Marks {
    /// Every `%`.
    percents: u64,
    /// Every `+`, in a mode that makes it a space.
    pluses: u64,
    /// The hex digits, in a mode that checks them.
    digits: u64,
}

impl Marks {
    /// The bytes of `src`, 4 to 63 of them, that may change.
    #[inline(always)]
    fn changes<M: Mode>(token: Lanes, src: &[u8]) -> Marks {
        Marks {
            percents: masks_of(token, src, Some(b'%')),
            pluses: if M::PLUS { masks_of(token, src, Some(b'+')) } else { 0 },
            digits: 0,
        }
    }

    /// The `%` that start an escape in an input of `len` bytes, at most 64, or in a strict mode the position of the
    /// first that starts none.
    ///
    /// The escapes do not overlap and lie within the input, except that in a mode that checks nothing they may overlap
    /// in input that breaks its precondition, for which [`decode_each`] takes care.
    #[inline(always)]
    const fn escapes<M: Mode>(self, len: usize) -> Result<u64, usize> {
        if !M::CHECKS {
            return Ok(self.percents & (u64::MAX >> (64 - len) >> 2));
        }
        let whole = self.percents & self.digits >> 1 & self.digits >> 2;
        if M::STRICT && whole != self.percents {
            return Err((whole ^ self.percents).trailing_zeros() as usize);
        }
        Ok(whole)
    }
}

/// The value of every hex digit, and 0 for any other byte, `shift` bits further up.
const fn values(shift: u8) -> [u8; 256] {
    let mut table = [0; 256];
    let mut rest = table.as_mut_slice();
    let mut byte = 0u8;
    while let [value, tail @ ..] = rest {
        if let Some(digit) = hex::decode_digit(byte) {
            *value = digit << shift;
        }
        byte = byte.wrapping_add(1);
        rest = tail;
    }
    table
}

/// The upper four bits that a digit stands for as the first of an escape.
static UPPER: [u8; 256] = values(4);
/// The lower four bits that a digit stands for as the second of an escape.
static LOWER: [u8; 256] = values(0);

/// The octet of the escape `%` `hi` `lo`, whose digits are hex digits, from two tables: two loads and an OR, where the
/// arithmetic on two bytes takes ten steps and more in vectors, into which the compiler turns it.
#[inline(always)]
fn octet(hi: u8, lo: u8) -> u8 {
    #[expect(clippy::indexing_slicing, reason = "a byte indexes one of the 256 entries")]
    let octet = UPPER[usize::from(hi)] | LOWER[usize::from(lo)];
    octet
}

/// Decodes the escapes that `escapes`, not 0, marks among the bytes from `bytes` on into `out`, and returns by how much
/// the output is shorter than the input. After each escape `NEAR` bytes follow it, and `FAR` where the next is further
/// on and after the last, so those before the first have to be in `out` already.
///
/// # Safety
///
/// The three bytes of each escape are initialised, `FAR` bytes after each may be copied, and as many are writable after
/// the place in `out` that is as far from its start as the escape is from `bytes`. `NEAR` is `FAR` at most.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that reads and writes through pointers")]
unsafe fn decode_each<M: Mode, const NEAR: usize, const FAR: usize>(bytes: *const u8, mut escapes: u64, out: *mut u8) -> usize {
    let mut shorter = 0;
    let mut at = escapes.trailing_zeros() as usize;
    loop {
        if M::CHECKS {
            escapes &= escapes.wrapping_sub(1);
        } else {
            // A `%` in the place of a digit starts no escape, or the output would end before it starts.
            escapes &= !(0b111 << at);
        }
        // SAFETY: the escape lies within the bytes.
        let from = unsafe { bytes.add(at) };
        // SAFETY: each escape before gave one octet for three bytes, and this one starts after them.
        let to = unsafe { out.add(at - shorter) };
        // SAFETY: the escape has three initialised bytes, and an array of bytes needs no alignment.
        let [_, hi, lo] = unsafe { *from.cast::<[u8; 3]>() };
        // SAFETY: the caller says that this place is writable.
        unsafe {
            *to = octet(hi, lo);
        }
        let next = escapes.trailing_zeros() as usize;
        if NEAR == FAR || next > at + 3 + NEAR {
            // SAFETY: the caller says that `FAR` bytes after the escape may be copied, and written after its octet.
            unsafe {
                copy::<FAR>(from.add(3), to.add(1));
            }
        } else {
            // SAFETY: as above, and `NEAR` is no more.
            unsafe {
                copy::<NEAR>(from.add(3), to.add(1));
            }
        }
        shorter += 2;
        if escapes == 0 {
            return shorter;
        }
        at = next;
    }
}

/// Every third bit from bit 0 on: the `%` of a text in which every byte belongs to an escape.
const ESCAPES_ONLY: u64 = 0x9249_2492_4924_9249;

/// The places of the 21 escapes that a block starts with when it consists of escapes.
const WHOLE: u64 = u64::MAX >> 1;

/// [`decode_each`] for the bytes of `word`, at most eight, which stay in a register.
#[inline(always)]
fn decode_word<M: Mode>(word: u64, mut escapes: u64, out: &mut [u8; 16]) -> usize {
    copy_into(out, 0, &word.to_le_bytes());
    let mut shorter = 0;
    while escapes != 0 {
        let at = escapes.trailing_zeros() as usize;
        if M::CHECKS {
            escapes &= escapes - 1;
        } else {
            escapes &= !(0b111 << at);
        }
        let [_, hi, lo, ..] = (word >> (8 * at)).to_le_bytes();
        let after = (word >> (8 * at) >> 24).to_le_bytes();
        let octet = octet(hi, lo);
        let to = at - shorter;
        if let Some(slot) = out.get_mut(to..).and_then(<[u8]>::first_chunk_mut::<9>) {
            let [first, rest @ ..] = slot;
            *first = octet;
            *rest = after;
        }
        shorter += 2;
    }
    shorter
}

/// Decodes the input of `finish`, 4 to 63 bytes that fit `COPY`, in mode `M`; `TWICE` is twice `COPY`.
#[inline(always)]
pub(crate) fn decode_small<M: Mode, F: Stored, const COPY: usize, const TWICE: usize>(token: Lanes, finish: F) -> F::Answer {
    const { assert!(TWICE == 2 * COPY && COPY <= BLOCK, "a copy may start at every byte of the first half") };
    let src = finish.src();
    let len = src.len();
    if COPY == 16
        && !M::PLUS
        && let Some(word) = one_word(src)
    {
        let lanes = token.word(word);
        let percents = marked(token, lanes, Some(b'%'));
        if percents == 0 {
            return finish.unchanged();
        }
        let marks = Marks {
            percents,
            pluses: 0,
            digits: if M::CHECKS { marked(token, lanes, None) } else { 0 },
        };
        let escapes = match marks.escapes::<M>(len) {
            Ok(0) => return finish.unchanged(),
            Ok(escapes) => escapes,
            Err(at) => return finish.fault(at),
        };
        let mut out = [0u8; 16];
        let shorter = decode_word::<M>(word, escapes, &mut out);
        return finish.output(&out, len - shorter);
    }
    if len < 4 || len > COPY || len >= 64 {
        return scalar::decode_small::<M, F>(finish);
    }
    // Whether anything may change comes first and alone, since for most input nothing does.
    let marks = Marks::changes::<M>(token, src);
    if marks.percents | marks.pluses == 0 {
        return finish.unchanged();
    }
    let digits = if M::CHECKS { masks_of(token, src, None) } else { 0 };
    let escapes = match (Marks { digits, ..marks }).escapes::<M>(len) {
        Ok(0) if marks.pluses == 0 => return finish.unchanged(),
        Ok(escapes) => escapes,
        Err(at) => return finish.fault(at),
    };
    let mut out = [0u8; TWICE];
    if escapes == ESCAPES_ONLY & ((1 << len) - 1) && len.is_multiple_of(3) {
        for (&[_, hi, lo], out) in src.as_chunks::<3>().0.iter().zip(&mut out) {
            *out = octet(hi, lo);
        }
        return finish.output(&out, len / 3);
    }
    // The copies take what is behind the input to `out` too, whose bytes all have to stay initialised.
    let mut bytes = [0u8; 2 * BLOCK + 8];
    let (input, output) = (bytes.as_mut_ptr(), out.as_mut_ptr());
    #[expect(unsafe_code, reason = "a kernel that writes through pointers")]
    // SAFETY: the input fits both buffers.
    unsafe {
        put_literals::<M>(token, src, input, output);
    }
    if escapes == 0 {
        return finish.output(&out, len);
    }
    #[expect(unsafe_code, reason = "a kernel that reads and writes through pointers")]
    // SAFETY: the escapes lie within the input, both buffers are initialised, and after each of the first `COPY` bytes
    // of either there are `COPY` more.
    let shorter = unsafe { decode_each::<M, COPY, COPY>(input, escapes, output) };
    finish.output(&out, len - shorter)
}

/// The lanes of `lanes` equal to `needle`, or without one the hex digits.
///
/// The test is a value rather than a closure, since a closure is not always inlined into the function compiled with the
/// vector feature, and every intrinsic in it then stays a call.
#[inline(always)]
fn marked(token: Lanes, lanes: Lanes, needle: Option<u8>) -> u64 {
    match needle {
        Some(byte) => lanes.eq(token.splat(byte)).mask(),
        None => lanes.hex().mask(),
    }
}

/// The mask of the bytes of `src`, 4 to 63 of them, that equal `needle`, or without one of the hex digits.
#[inline(always)]
fn masks_of(token: Lanes, src: &[u8], needle: Option<u8>) -> u64 {
    let len = src.len();
    if let Some(last) = src.last_chunk::<16>() {
        let mut mask = marked(token, token.load(last), needle) << (len - 16);
        for (n, chunk) in Lanes::split(src).0.iter().take(3).enumerate() {
            mask |= marked(token, token.load(chunk), needle) << (16 * n);
        }
        return mask;
    }
    let Some((lanes, half)) = two_words(token, src) else {
        return 0;
    };
    let (mask, part) = (marked(token, lanes, needle), (1 << half) - 1);
    mask & part | (mask >> half & part) << (len - half)
}

/// `lanes` with a space for each `+` in a mode that says so.
#[inline(always)]
fn literals<M: Mode>(lanes: Lanes) -> Lanes {
    if M::PLUS { lanes.with_spaces() } else { lanes }
}

/// Writes `src`, 4 to 63 bytes, to `first` and to `second`, with a space for each `+` in a mode that says so.
///
/// # Safety
///
/// As many bytes as `src` has are writable from both on.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that writes through pointers")]
unsafe fn put_literals<M: Mode>(token: Lanes, src: &[u8], first: *mut u8, second: *mut u8) {
    let len = src.len();
    if let Some(last) = src.last_chunk::<16>() {
        for (n, chunk) in Lanes::split(src).0.iter().take(3).enumerate() {
            // SAFETY: the chunk is a part of `src`, which both have room for.
            unsafe {
                literals::<M>(token.load(chunk)).store_both(first.add(16 * n), second.add(16 * n));
            }
        }
        // SAFETY: as above.
        unsafe {
            literals::<M>(token.load(last)).store_both(first.add(len - 16), second.add(len - 16));
        }
    } else if let Some((lanes, half)) = two_words(token, src) {
        // SAFETY: as above.
        unsafe {
            literals::<M>(lanes).store_halves(half, len - half, first);
        }
        // SAFETY: as above.
        unsafe {
            literals::<M>(lanes).store_halves(half, len - half, second);
        }
    }
}

/// Decodes the first bytes of the block at `bytes`, of which `len` are input, into `out`, and returns how many those
/// are and the length of their output: all of them, or those before a `%` that is one of the last two of a whole block,
/// whose digits the next block has. In a strict mode the position of the first `%` that starts no escape.
///
/// # Safety
///
/// `len` is 1 to 64, the block is initialised, another one after it is readable, and two are writable from `out` on.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that reads and writes through pointers")]
unsafe fn decode_block<M: Mode>(token: Lanes, bytes: *const u8, len: usize, out: *mut u8) -> Result<(usize, usize), usize> {
    // SAFETY: the caller says that the block is initialised, and an array of bytes needs no alignment.
    let block = unsafe { &*bytes.cast::<[u8; BLOCK]>() };
    let (chunks, _) = Lanes::split(block);
    let mut lanes = [token; 4];
    for (lanes, chunk) in lanes.iter_mut().zip(chunks) {
        *lanes = token.load(chunk);
    }
    let mut percents = lanes;
    for lanes in &mut percents {
        *lanes = lanes.eq(token.splat(b'%'));
    }
    let mut marks = Marks {
        percents: Lanes::masks(percents),
        ..Marks::default()
    };
    let mut plain = MaybeUninit::<[u8; 2 * BLOCK]>::uninit();
    let mut from = bytes;
    if M::PLUS {
        // The copies take the bytes from where every `+` is a space.
        let plain = plain.as_mut_ptr().cast::<u8>();
        from = plain;
        for (n, lanes) in lanes.iter().enumerate() {
            // SAFETY: the buffer has two blocks, and so has the room.
            unsafe {
                lanes.with_spaces().store_both(plain.add(16 * n), out.add(16 * n));
            }
        }
    } else {
        // SAFETY: a block is readable, and two are writable.
        unsafe {
            copy::<BLOCK>(bytes, out);
        }
    }
    if marks.percents == 0 {
        return Ok((len, len));
    }
    let cut = marks.percents >> (BLOCK - 2);
    let len = if len == BLOCK && cut != 0 {
        BLOCK - 2 + cut.trailing_zeros() as usize
    } else {
        len
    };
    marks.percents &= u64::MAX >> (BLOCK - len);
    if M::CHECKS {
        let mut digits = lanes;
        for lanes in &mut digits {
            *lanes = lanes.hex();
        }
        marks.digits = Lanes::masks(digits);
    }
    let escapes = marks.escapes::<M>(len)?;
    if escapes == 0 {
        return Ok((len, len));
    }
    if escapes & WHOLE == ESCAPES_ONLY & WHOLE {
        // SAFETY: two blocks are writable, and bytes that may not be initialised take any.
        let out = unsafe { &mut *out.cast::<[MaybeUninit<u8>; 21]>() };
        let (whole, _) = block.split_at(63);
        for (&[_, hi, lo], out) in whole.as_chunks::<3>().0.iter().zip(out) {
            out.write(octet(hi, lo));
        }
        return Ok((63, 21));
    }
    // The escapes lie within the block, after which there is another in what is read and in the room.
    let shorter = if escapes.count_ones() <= SPARSE {
        // SAFETY: as said above.
        unsafe { decode_each::<M, BLOCK, BLOCK>(from, escapes, out) }
    } else {
        // SAFETY: as said above.
        unsafe { decode_each::<M, 16, BLOCK>(from, escapes, out) }
    };
    Ok((len, len - shorter))
}

/// The decoder of blocks for an output that `F` takes, in mode `M`.
pub(crate) struct Blocks<M, F>(Lanes, PhantomData<(M, F)>);

impl<M, F> Blocks<M, F> {
    /// The decoder on the vectors of `token`.
    #[inline(always)]
    pub(crate) const fn new(token: Lanes) -> Blocks<M, F> {
        Blocks(token, PhantomData)
    }
}

impl<M: Mode, F: Stored> InPlace for Blocks<M, F> {
    #[inline(always)]
    fn decode(self, src: &[u8], room: &mut Room<'_>) -> Filled {
        /// The input that has to be left for a block to be decoded into a slice: the output of what follows the block
        /// is a third of it at least, and the copies of the block may reach a block further than its own output.
        const AHEAD: usize = 4 * BLOCK;
        let Blocks(token, _) = self;
        let least = if F::IN_SLICE { AHEAD } else { 2 * BLOCK };
        // From here on the room is written through this pointer alone, until the last use of it.
        let size = room.len();
        let out = room.start();
        let mut rest = src;
        let mut len = 0;
        while rest.len() >= least && size - len >= 2 * BLOCK {
            #[expect(unsafe_code, reason = "a kernel that reads and writes through pointers")]
            // SAFETY: two blocks are readable, and two are writable from the end of the output so far on.
            let decoded = unsafe { decode_block::<M>(token, rest.as_ptr(), BLOCK, out.add(len)) };
            let (read, wrote) = match decoded {
                Ok(done) => done,
                Err(at) => return Ok(Err(src.len() - rest.len() + at)),
            };
            rest = rest.get(read..).unwrap_or_default();
            len += wrote;
        }
        // What is left goes through buffers.
        while !rest.is_empty() {
            let mut bytes = [0u8; 2 * BLOCK];
            let from = if rest.len() >= 2 * BLOCK {
                rest.as_ptr()
            } else {
                fill(&mut bytes, rest);
                bytes.as_ptr()
            };
            let mut buffer = [MaybeUninit::<u8>::uninit(); 2 * BLOCK];
            #[expect(unsafe_code, reason = "a kernel that reads and writes through pointers")]
            // SAFETY: what is read has two blocks, and so has the buffer for the output.
            let decoded = unsafe { decode_block::<M>(token, from, rest.len().min(BLOCK), buffer.as_mut_ptr().cast()) };
            let (read, wrote) = match decoded {
                Ok(done) => done,
                Err(at) => return Ok(Err(src.len() - rest.len() + at)),
            };
            #[expect(unsafe_code, reason = "a kernel that says how many bytes it wrote")]
            // SAFETY: the first `wrote` bytes of the buffer are the output.
            let output = unsafe { written(&buffer, wrote) };
            len = room.copy(len, output).ok_or(NoRoom)?;
            rest = rest.get(read..).unwrap_or_default();
        }
        Ok(Ok(len))
    }
}

/// Writes `bytes`, shorter than two blocks, to the start of `out`.
#[inline(always)]
fn fill(out: &mut [u8; 2 * BLOCK], bytes: &[u8]) {
    let (Some(first), Some(last)) = (bytes.first_chunk::<BLOCK>(), bytes.last_chunk::<BLOCK>()) else {
        copy_into(out, 0, bytes);
        return;
    };
    // Two copies that overlap.
    if let Some(slot) = out.first_chunk_mut::<BLOCK>() {
        *slot = *first;
    }
    if let Some(slot) = out.get_mut(bytes.len() - BLOCK..).and_then(<[u8]>::first_chunk_mut::<BLOCK>) {
        *slot = *last;
    }
}
