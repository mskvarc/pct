//! Decoding in blocks of up to 64 bytes: every byte is classified once, the escapes of a block are one mask, and the
//! whole operation, its allocation included, runs inside one function compiled with the vector's feature.
//!
//! A block is one to four sixteens that hold the input in order, with zeros past its end. A zero is no `%`, no `+` and
//! no digit, so it comes out as a literal after the output, and the output is shorter by the zeros. For each block:
//!
//! - the lanes equal to `%` become one mask, and a block without one stays as it is;
//! - each lane gets its value as a hex digit once, and an escape's two digits come from that vector moved down by one
//!   and by two lanes, not from two more loads that are classified again;
//! - the lanes that hold digits, `found << 1 | found << 2`, are dropped by one table lookup and one shuffle for every
//!   eight lanes, whose output is one store of eight bytes. So a block of `N` sixteens never writes past `16 * N` bytes,
//!   the most it can hold, and needs no room beyond that.
//!
//! Every step over the vectors of a block is a loop or an always inlined function, never a closure given to `map` or
//! `from_fn`: such a closure may stay out of line, compiled without the vector's feature, and each intrinsic in it is
//! then a call.
#![expect(clippy::inline_always, reason = "the kernels must inline into the functions compiled with each vector feature")]

#[cfg(feature = "alloc")]
use crate::scan::whole::{Decoded, Whole};
use crate::scan::{
    Filled,
    Finish,
    NoRoom,
    copy_into,
    finish::{InPlace, Slice},
    mode::Mode,
    scalar,
    simd::{
        load::{slid, two_eights, two_fours, vectors},
        vector::{DecodeLanes, Expand, ONES, Vector, Words},
    },
};
use core::marker::PhantomData;

/// A [`Finish`] that says how the vectors store what it takes.
pub(crate) trait Stored: Finish {
    /// Whether the output goes to a caller's slice, and not to a vector that is cut to it.
    ///
    /// Nothing past such an output is written, where eight lanes are stored whole however few of them are kept. And such
    /// an output is often read back at once. The two halves of a single vector are therefore joined in a register and
    /// stored once, since a load that spans two stores waits for both to reach the cache: a caller that compares an
    /// output of up to eight bytes, one load, took 1.11 to 1.17 times the time with two stores, and longer ones the same
    /// (the x86 measurement of 2026-12-22). A new vector gets the two stores, which are fewer steps, and the return from
    /// the allocator hides the wait.
    const IN_SLICE: bool;
}

impl Stored for Slice<'_, '_> {
    const IN_SLICE: bool = true;
}

#[cfg(feature = "alloc")]
impl<'a, R: Decoded<'a>> Stored for Whole<'a, R> {
    const IN_SLICE: bool = false;
}

/// A table of vectors at the alignment of one, which lets SSE code shuffle by an entry in memory.
#[repr(align(16))]
struct Aligned<T>(T);

/// For every set of kept lanes among eight, as a mask, the indices of the kept lanes in order, and `0x80`, which picks
/// zero, after them.
const COMPRESSIONS: &Aligned<[[u8; 16]; 256]> = &Aligned({
    let mut table = [[0x80; 16]; 256];
    let mut rest = table.as_mut_slice();
    let mut mask = 0u32;
    while let [entry, tail @ ..] = rest {
        let mut slots = entry.as_mut_slice();
        let mut lane = 0u8;
        while lane < 8 {
            if mask >> lane & 1 != 0
                && let [slot, after @ ..] = slots
            {
                *slot = lane;
                slots = after;
            }
            lane += 1;
        }
        mask += 1;
        rest = tail;
    }
    table
});

/// Indices that move the lanes of a vector up: the sixteen from `16 - k` on pick zero into lanes 0 to `k - 1` and lanes
/// 0 to `15 - k` after them.
const RISE: &[u8; 32] = &{
    let mut rise = [0x80; 32];
    let (_, mut rest) = rise.as_mut_slice().split_at_mut(16);
    let mut lane = 0;
    while let [index, tail @ ..] = rest {
        *index = lane;
        lane += 1;
        rest = tail;
    }
    rise
};

/// The lanes of `v` that decoding in mode `M` stops at: those that hold a `%`, and a `+` where it becomes a space.
#[inline(always)]
fn stop_lanes<V: Vector, M: Mode>(v: V) -> V {
    let percent = v.eq(v.splat(b'%'));
    if M::PLUS { percent.or(v.eq(v.splat(b'+'))) } else { percent }
}

/// Whether `bytes`, at most 32 of them, hold nothing that decoding in mode `M` stops at, from one or two vectors of
/// overlapping loads. Each length has a test of its own, so that every one reads its mask straight from its compare.
#[inline(always)]
pub(crate) fn nothing_to_decode<V: Words, M: Mode>(token: V, bytes: &[u8]) -> bool {
    if let (Some(first), Some(last)) = (bytes.first_chunk::<16>(), bytes.last_chunk::<16>()) {
        !stop_lanes::<V, M>(token.load(first)).or(stop_lanes::<V, M>(token.load(last))).any()
    } else if let Some(words) = two_eights(token, bytes) {
        !stop_lanes::<V, M>(words).any()
    } else if let Some(words) = two_fours(token, bytes) {
        !stop_lanes::<V, M>(words).any()
    } else {
        !bytes.iter().any(|&byte| byte == b'%' || M::PLUS && byte == b'+')
    }
}

/// Decodes the input of `finish`, shorter than 64 bytes, in mode `M`: an input that fits one sixteen for an `N` of 1, two
/// for 2, and three or four for 4.
///
/// Each backend compiles a function for each of the three, so that a short input does not pay for the registers that the
/// code of longer input saves.
#[inline(always)]
pub(crate) fn decode_small<V: DecodeLanes, M: Mode, F: Stored, const N: usize>(token: V, finish: F) -> F::Answer {
    let decoded = match (N, V::LANES) {
        (1, _) => decode_vectors::<V::Narrow, M, F, 1, 1, 16>(token.narrow(), finish),
        (2, 32) => decode_vectors::<V, M, F, 2, 1, 32>(token, finish),
        (2, _) => decode_vectors::<V, M, F, 2, 2, 32>(token, finish),
        // Three sixteens cost less than two vectors of 32 lanes, and four cost more.
        _ if finish.src().len() <= 48 => decode_vectors::<V::Narrow, M, F, 3, 3, 48>(token.narrow(), finish),
        (_, 32) => decode_vectors::<V, M, F, 4, 2, 64>(token, finish),
        _ => decode_vectors::<V, M, F, 4, 4, 64>(token, finish),
    };
    match decoded {
        Ok(answer) => answer,
        Err(finish) => decode_fewest::<M, F>(finish),
    }
}

/// Decodes the input of `finish`, 64 bytes or more, in which nothing changes before `first`, in mode `M`.
#[inline(always)]
pub(crate) fn decode_long<V: DecodeLanes, M: Mode, F: Stored>(token: V, finish: F, first: usize) -> F::Answer {
    finish.in_place(first, Blocks::<V, M, F>(token, PhantomData))
}

/// Decodes fewer than four bytes, which fill no vector, out of line, so that the loop costs the kernel no register.
#[cold]
#[inline(never)]
fn decode_fewest<M: Mode, F: Stored>(finish: F) -> F::Answer {
    scalar::decode_small::<M, F>(finish)
}

/// The decoder of blocks of 64 bytes with the vectors of the token, for an output that `F` takes.
struct Blocks<V, M, F>(V, PhantomData<(M, F)>);

impl<V: DecodeLanes, M: Mode, F: Stored> InPlace for Blocks<V, M, F> {
    #[inline(always)]
    fn decode(self, src: &[u8], out: &mut [u8]) -> Filled {
        let Blocks(token, _) = self;
        if V::LANES == 32 {
            decode_blocks::<V, M, F, 2>(token, src, out)
        } else {
            decode_blocks::<V, M, F, 4>(token, src, out)
        }
    }
}

/// The escapes of the block before, whose digits may reach into this one, as their mask there.
#[derive(Clone, Copy)]
struct Carry(u64);

impl Carry {
    /// The lanes of this block that hold digits of an escape in the one before.
    #[inline(always)]
    const fn lanes(self) -> u64 {
        self.0 >> 63 | self.0 >> 62
    }
}

/// A block of the input: its bytes, and for every lane the value it has as a hex digit and whether it is one.
struct Block<V, const W: usize> {
    /// The bytes.
    bytes: [V; W],
    /// The value of each lane as a hex digit.
    values: [V; W],
    /// The value of the lanes after the block.
    values_after: V,
    /// The lanes that are hex digits; unused in a mode that checks nothing.
    digits: [V; W],
    /// The same after the block.
    digits_after: V,
    /// The mask of the lanes that are none, and of every bit past the block, since no digit is there either: an escape
    /// cut by the end of the block shows. Only a strict mode reads it.
    no_digits: u64,
}

/// The vector after the `k`th of `lanes`, which `after` follows.
#[inline(always)]
fn next<V: Copy, const W: usize>(lanes: &[V; W], after: V, k: usize) -> V {
    lanes.get(k + 1).copied().unwrap_or(after)
}

/// The value of every lane as a hex digit, and in a mode that checks the lanes that are one.
#[inline(always)]
fn classify<V: DecodeLanes, M: Mode>(lanes: V) -> (V, V) {
    (lanes.hex_value(), if M::CHECKS { lanes.hex() } else { lanes })
}

impl<V: DecodeLanes, const W: usize> Block<V, W> {
    /// The block of `bytes`, which `after` follows.
    #[inline(always)]
    fn new<M: Mode>(bytes: [V; W], after: V) -> Block<V, W> {
        let (values_after, digits_after) = classify::<V, M>(after);
        let (mut values, mut digits) = (bytes, bytes);
        for ((value, digit), &lanes) in values.iter_mut().zip(&mut digits).zip(&bytes) {
            (*value, *digit) = classify::<V, M>(lanes);
        }
        Block {
            bytes,
            values,
            values_after,
            digits,
            digits_after,
            no_digits: if M::STRICT { !V::masks(digits) } else { 0 },
        }
    }

    /// The lanes that hold the `%` of an escape. A strict mode takes every `%` for one and checks the digits apart.
    #[inline(always)]
    fn escapes<M: Mode>(&self, token: V) -> [V; W] {
        let percent = token.splat(b'%');
        let mut escapes = self.bytes;
        for (k, lanes) in escapes.iter_mut().enumerate() {
            *lanes = lanes.eq(percent);
            if M::CHECKS && !M::STRICT {
                let follow = next(&self.digits, self.digits_after, k);
                #[expect(clippy::indexing_slicing, reason = "the arrays have one length")]
                let digits = self.digits[k];
                *lanes = lanes.and(digits.one_on(follow)).and(digits.two_on(follow));
            }
        }
        escapes
    }

    /// The `k`th vector decoded in place: the `%` of each of `escapes` as its octet and a `+` as the mode says, the
    /// digits still there.
    #[inline(always)]
    fn decoded<M: Mode>(&self, token: V, escapes: &[V; W], k: usize) -> V {
        #[expect(clippy::indexing_slicing, reason = "every caller counts to the length of the arrays")]
        let (bytes, values, escapes) = (self.bytes[k], self.values[k], escapes[k]);
        let follow = next(&self.values, self.values_after, k);
        let octets = V::pack(values.one_on(follow), values.two_on(follow));
        let literals = if M::PLUS {
            V::select(bytes.eq(token.splat(b'+')), token.splat(b' '), bytes)
        } else {
            bytes
        };
        V::select(escapes, octets, literals)
    }

    /// Writes the lanes that `kept` marks to `out` in order, decoded, and returns how many: the two halves of a single
    /// vector of sixteen lanes as one store when `joined` says so.
    #[inline(always)]
    fn compact<M: Mode>(&self, token: V, escapes: &[V; W], mut kept: u64, joined: bool, out: &mut [u8]) -> usize {
        let narrow = token.narrow();
        if W * V::LANES == 16
            && joined
            && let Some(out) = out.first_chunk_mut::<16>()
        {
            let lanes = self.decoded::<M>(token, escapes, 0).sixteen(0);
            let [front, back, ..] = kept.to_le_bytes();
            let ((front, count), (back, more)) = (half(lanes, narrow, front), half(lanes.upper(), narrow, back));
            let back = match RISE.get(16 - count.min(16)..).and_then(<[u8]>::first_chunk::<16>) {
                Some(rise) => back.pick(narrow.load(rise)),
                None => back,
            };
            front.or(back).store(out);
            return count + more;
        }
        let mut len = 0;
        for k in 0..W {
            let wide = self.decoded::<M>(token, escapes, k);
            for sixteen in 0..V::LANES / 16 {
                let lanes = wide.sixteen(sixteen);
                for lanes in [lanes, lanes.upper()] {
                    let [mask, ..] = kept.to_le_bytes();
                    kept >>= 8;
                    let (lanes, count) = half(lanes, narrow, mask);
                    if let Some(slot) = out.get_mut(len..).and_then(<[u8]>::first_chunk_mut::<8>) {
                        lanes.store_low(slot);
                    }
                    len += count;
                }
            }
        }
        len
    }
}

/// The first eight lanes of `lanes` that `mask` keeps, in order from lane 0 with zeros after them, and how many.
#[inline(always)]
fn half<V: Expand>(lanes: V, token: V, mask: u8) -> (V, usize) {
    #[expect(clippy::indexing_slicing, reason = "a byte indexes one of the 256 entries")]
    let (order, count) = (&COMPRESSIONS.0[usize::from(mask)], ONES[usize::from(mask)]);
    (lanes.pick(token.load(order)), usize::from(count))
}

/// The first fault of a block in a strict mode, whose `%` lanes are `found` and of which `no_digits` hold no digit: the
/// position of the `%` from the start of the block, below zero when it lies in the block before.
#[inline(always)]
const fn fault(found: u64, carry: Carry, no_digits: u64) -> Option<isize> {
    let second = found << 2 | carry.0 >> 62;
    let faults = (found << 1 | found << 2 | carry.lanes()) & no_digits;
    if faults == 0 {
        return None;
    }
    // The byte belongs to the `%` two bytes back when there is one, and else to the one before it.
    let at = faults.trailing_zeros().cast_signed();
    let back = if second >> at & 1 == 0 { 1 } else { 2 };
    Some((at - back) as isize)
}

/// The lanes of `vectors` that decoding in mode `M` stops at, as one mask.
#[inline(always)]
fn stops<V: Vector, M: Mode, const W: usize>(mut vectors: [V; W]) -> u64 {
    for lanes in &mut vectors {
        *lanes = stop_lanes::<V, M>(*lanes);
    }
    V::masks(vectors)
}

/// The sixteens of `narrow`, one or two to a vector, as `W` vectors.
#[inline(always)]
fn widen<V: DecodeLanes, const N: usize, const W: usize>(token: V, narrow: [V::Narrow; N]) -> [V; W] {
    let mut wide = [token; W];
    let zero = token.narrow().splat(0);
    for (k, lanes) in wide.iter_mut().enumerate() {
        let first = k * (V::LANES / 16);
        *lanes = token.join([narrow.get(first).copied().unwrap_or(zero), narrow.get(first + 1).copied().unwrap_or(zero)]);
    }
    wide
}

/// Decodes the input of `finish`, which fills `N` sixteens as [`vectors`] says, as `W` vectors in mode `M`; gives
/// `finish` back for fewer than four bytes.
#[inline(always)]
fn decode_vectors<V: DecodeLanes, M: Mode, F: Stored, const N: usize, const W: usize, const ROOM: usize>(token: V, finish: F) -> Result<F::Answer, F> {
    let src = finish.src();
    let Some(narrow) = vectors::<V::Narrow, N>(token.narrow(), src) else {
        return Err(finish);
    };
    let padding = V::LANES * W - src.len();
    let bytes = widen::<V, N, W>(token, narrow);
    // Whether anything may change comes first and alone, since for most input nothing does.
    let stops = stops::<V, M, W>(bytes);
    if stops == 0 {
        return Ok(finish.unchanged());
    }
    let block = Block::new::<M>(bytes, token.splat(0));
    let escapes = block.escapes::<M>(token);
    let found = if M::AS_VALID { stops } else { V::masks(escapes) };
    // In a lenient mode a `%` that starts no escape stays, and so may the whole input.
    if !M::AS_VALID && found == 0 && !(M::PLUS && src.contains(&b'+')) {
        return Ok(finish.unchanged());
    }
    if M::STRICT
        && let Some(at) = fault(found, Carry(0), block.no_digits)
    {
        return Ok(finish.fault(at.unsigned_abs()));
    }
    let mut out = [0u8; ROOM];
    let len = block.compact::<M>(token, &escapes, !(found << 1 | found << 2), F::IN_SLICE, &mut out);
    // Every lane past the input is kept, unless the input breaks the precondition of the mode that checks nothing: the
    // length then wraps past `out`, where a subtraction would panic in a debug build.
    Ok(finish.output(&out, len.wrapping_sub(padding)))
}

/// The sixteen bytes of `rest` from `at` on, with zeros past its end, where `ends` holds its last sixteen bytes.
#[inline(always)]
fn sixteen<V: Expand>(token: V, rest: &[u8], ends: V, at: usize) -> V {
    match rest.get(at..).and_then(<[u8]>::first_chunk::<16>) {
        Some(chunk) => token.load(chunk),
        None if at < rest.len() => slid(token, ends, at + 16 - rest.len()),
        None => token.splat(0),
    }
}

/// Decodes `src`, 64 bytes or more, in mode `M` into `out`, a block of `W` vectors at a time.
///
/// The last block holds the bytes after the last whole one, from loads that overlap those before. A block whose stores
/// may not fit, or may reach past the output in a slice, goes through a buffer.
#[inline(always)]
fn decode_blocks<V: DecodeLanes, M: Mode, F: Stored, const W: usize>(token: V, src: &[u8], out: &mut [u8]) -> Filled {
    let narrow = token.narrow();
    let ends = src.last_chunk::<16>().map_or([0; 16], |last| *last);
    let ends = narrow.load(&ends);
    let mut buffer = [0u8; 64];
    let mut written = 0;
    let mut start = 0;
    let mut carry = Carry(0);
    while let Some(rest) = src.get(start..) {
        let filled = rest.len().min(64);
        let mut bytes = [token; W];
        if let Some(whole) = rest.first_chunk::<64>() {
            let (chunks, _) = V::split(whole);
            for (lanes, chunk) in bytes.iter_mut().zip(chunks) {
                *lanes = token.load(chunk);
            }
        } else {
            let mut sixteens = [narrow; 4];
            for (k, lanes) in sixteens.iter_mut().enumerate() {
                *lanes = sixteen(narrow, rest, ends, 16 * k);
            }
            bytes = widen::<V, 4, W>(token, sixteens);
        }
        let stops = stops::<V, M, W>(bytes);
        // The stores of a block reach at most eight bytes past its output. In a slice those must be output yet to come,
        // of which 24 more bytes of input give eight at least, two of them the end of an escape in this block.
        let direct = filled == 64 && out.len() - written >= 64 && (!F::IN_SLICE || rest.len() >= 64 + 24);
        let room = match out.get_mut(written..).and_then(<[u8]>::first_chunk_mut::<64>) {
            Some(room) if direct => room,
            Some(_) | None => &mut buffer,
        };
        let len = if stops | carry.lanes() == 0 {
            // A block that stays as it is.
            let (slots, _) = room.as_chunks_mut::<16>();
            for (k, slot) in slots.iter_mut().enumerate() {
                let sixteens = V::LANES / 16;
                if let Some(lanes) = bytes.get(k / sixteens) {
                    lanes.sixteen(k % sixteens).store(slot);
                }
            }
            carry = Carry(0);
            filled
        } else {
            let after = sixteen(narrow, rest, ends, 64);
            let block = Block::new::<M>(bytes, token.join([after, narrow.splat(0)]));
            let escapes = block.escapes::<M>(token);
            let found = if M::AS_VALID { stops } else { V::masks(escapes) };
            if M::STRICT
                && let Some(at) = fault(found, carry, block.no_digits)
            {
                return Ok(Err(start.wrapping_add_signed(at)));
            }
            let kept = !(found << 1 | found << 2 | carry.lanes());
            carry = Carry(found);
            block.compact::<M>(token, &escapes, kept, false, room).saturating_sub(64 - filled)
        };
        if !direct {
            if out.len() - written < len {
                no_room();
                return Err(NoRoom);
            }
            copy_into(out, written, buffer.get(..len).unwrap_or_default());
        }
        written += len;
        start += 64;
    }
    Ok(Ok(written))
}

/// Marks the branch it stands in as one hardly ever taken, as `core::hint::cold_path` does from Rust 1.95 on.
///
/// The only such mark of the kernels: here it moves the branch out of the loop, and `Pct::new` and `decode` of 280 bytes
/// and more take 0.95 to 0.98 times their time on an i5-8250U, whatever order the linker puts the functions in. On every
/// other branch that is rarely taken a mark gained as often as it lost (the measurements of 2026-12-22).
#[cold]
#[inline(always)]
const fn no_room() {}
