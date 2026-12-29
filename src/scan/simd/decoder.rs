//! Decoding: input shorter than 64 bytes as one block, and longer input a step of 32 bytes at a time. The whole
//! operation, its allocation included, runs inside one function compiled with the vector's feature.
//!
//! A block is one to four sixteens that hold the input in order, with zeros past its end. A zero is no `%`, no `+` and
//! no digit, so it comes out as a literal after the output, and the output is shorter by the zeros. For each block, or
//! step:
//!
//! - the lanes equal to `%` become one mask, and a block without one stays as it is;
//! - each lane gets its value as a hex digit once, and an escape's two digits come from that vector moved down by one
//!   and by two lanes, not from two more loads that are classified again;
//! - the lanes that hold digits, `found << 1 | found << 2`, are dropped by one shuffle of the vector, whose order comes
//!   from one table lookup for every eight lanes. Each eight lanes are one store of eight bytes. So a block of `N`
//!   sixteens never writes past `16 * N` bytes, the most it can hold, and needs no room beyond that.
//!
//! A step takes the digits of its escapes from the bytes two further on, the last of which belong to the next step, so
//! it looks at no byte twice. [`decode_steps`] says how the last steps of an input end with it.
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
    Room,
    finish::{InPlace, Slice},
    mode::Mode,
    scalar,
    simd::{
        load::{four_fours, two_eights, two_fours, vectors},
        tables::kept_of,
        vector::{Compact, DecodeLanes, Expand, Vector, Words},
        wide::{STEP, Wide, low_half},
    },
    written as written_bytes,
};
use core::{marker::PhantomData, mem::MaybeUninit};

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

impl<const WHOLE: bool> Stored for Slice<'_, '_, WHOLE> {
    const IN_SLICE: bool = WHOLE;
}

#[cfg(feature = "alloc")]
impl<'a, R: Decoded<'a>> Stored for Whole<'a, R> {
    const IN_SLICE: bool = false;
}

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
    let percent = v.eq(v.splat(b'%')).opaque();
    if M::PLUS { percent.or(v.eq(v.splat(b'+')).opaque()) } else { percent }
}

/// Whether `bytes`, at most 32 of them, hold nothing that decoding in mode `M` stops at, from one or two vectors of
/// overlapping loads. Each length has a test of its own, so that every one reads its mask straight from its compare.
///
/// With `trusted` the caller says that every `%` starts an escape or stays as it is, so that fewer than three bytes
/// hold none that changes. With `one_way` four to fifteen bytes take one way, as [`four_fours`] says.
#[inline(always)]
pub(crate) fn nothing_to_decode<V: Words, M: Mode>(token: V, bytes: &[u8], trusted: bool, one_way: bool) -> bool {
    if let (Some(first), Some(last)) = (bytes.first_chunk::<16>(), bytes.last_chunk::<16>()) {
        !stop_lanes::<V, M>(token.load(first)).or(stop_lanes::<V, M>(token.load(last))).any()
    } else if one_way && let Some(words) = four_fours(token, bytes) {
        !stop_lanes::<V, M>(words).any()
    } else if let Some(words) = two_eights(token, bytes) {
        !stop_lanes::<V, M>(words).any()
    } else if let Some(words) = two_fours(token, bytes) {
        !stop_lanes::<V, M>(words).any()
    } else {
        trusted && !M::PLUS && bytes.len() < 3 || !bytes.iter().any(|&byte| byte == b'%' || M::PLUS && byte == b'+')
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
pub(crate) fn decode_long<V: Wide, M: Mode, F: Stored>(token: V, finish: F, first: usize) -> F::Answer {
    #[expect(unsafe_code, reason = "a vector takes the length that the decoder gives")]
    // SAFETY: the decoder gives the length of the output that it has written from the start of the room on.
    unsafe {
        finish.in_place(first, Steps::<V, M, F>(token, PhantomData))
    }
}

/// Decodes fewer than four bytes, which fill no vector, out of line, so that the loop costs the kernel no register.
#[cold]
#[inline(never)]
fn decode_fewest<M: Mode, F: Stored>(finish: F) -> F::Answer {
    scalar::decode_small::<M, F>(finish)
}

/// The decoder of long input with the vectors of the token, for an output that `F` takes.
struct Steps<V, M, F>(V, PhantomData<(M, F)>);

impl<V: Wide, M: Mode, F: Stored> InPlace for Steps<V, M, F> {
    #[inline(always)]
    fn decode(self, src: &[u8], room: &mut Room<'_>) -> Filled {
        let Steps(token, _) = self;
        decode_steps::<V, M>(token, src, room, F::IN_SLICE)
    }
}

/// The position of the first `%` of `src` that starts no escape, for input in which a decoder has met one.
///
/// A decoder of long input asks once, at the end, whether it has met a fault, and what it has written until then is
/// dropped, so the position is looked for here, in input that is read a second time.
#[cold]
#[inline(never)]
fn first_fault(src: &[u8]) -> usize {
    scalar::validate(src).err().unwrap_or(src.len())
}

/// How many steps in a row that are full of escapes make a run of them worth trying.
const RUN: u32 = 2;

/// Where a decoder stands between two steps.
#[derive(Clone, Copy)]
struct Place<V: Wide> {
    /// How many bytes of the input are decoded.
    at: usize,
    /// The length of the output.
    written: usize,
    /// The digits of the bytes one before those that give the step's second digits, of which only the last is needed.
    before: V,
    /// The lanes of the next step that hold digits of an escape in this one.
    carry: u64,
    /// Whether a strict mode has met a `%` that starts no escape.
    faults: V::Faults,
}

/// Decodes the step `bytes`, whose lanes hold a `%` where `percents` says, with the mask `found`, to `out`, all but the
/// first `shared` of its lanes, and moves `place` past it. `ahead` are the bytes two further on.
///
/// Every byte is classified as a digit once, in the vector that lies two bytes further on than the step: that gives the
/// second digit of every escape in the lane of its `%`, and moved up by one lane, with the last of the step before, the
/// first. The lanes of the digits are then dropped by one shuffle.
///
/// # Safety
///
/// The 32 bytes from `out` on are writable.
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
#[inline(always)]
unsafe fn decode_step<V: Wide, M: Mode>(place: &mut Place<V>, bytes: V, percents: V, found: u32, ahead: V, shared: usize, out: *mut u8) -> usize {
    let second = ahead.digit(M::CHECKS);
    let first = second.before(place.before);
    place.before = second;
    let (escapes, starts) = if M::AS_VALID {
        (percents, found)
    } else {
        let escapes = percents.escapes(first, second);
        (escapes, escapes.mask())
    };
    if M::STRICT {
        place.faults = percents.faults(found, first, second, place.faults);
    }
    let decoded = V::select(escapes, V::octet(first, second), literals::<V, M>(bytes));
    let dropped = u64::from(starts) << 1 | u64::from(starts) << 2 | place.carry << shared | ((1 << shared) - 1);
    place.carry = dropped >> STEP;
    // SAFETY: the caller has 32 writable bytes from `out` on.
    unsafe { decoded.compact(low_half(dropped), out) }
}

/// Decodes `src`, 64 bytes or more, in mode `M` into `room`, a step of 32 bytes at a time.
///
/// While enough bytes follow a step, and 32 of the room are left, its output goes there directly, and otherwise as
/// [`decode_last`] says. After two steps in a row without a `%` the kernel copies until it meets one. The last step is
/// the last 32 bytes, without the lanes that the one before has decoded, and nothing follows it that could be a digit.
/// Where escapes follow one another for two steps, or from the start, they are taken three bytes at a time.
///
/// `in_slice` says that the room is a caller's slice, of which no byte past the output may change.
#[inline(always)]
fn decode_steps<V: Wide, M: Mode>(token: V, src: &[u8], room: &mut Room<'_>, in_slice: bool) -> Filled {
    // Where the last step starts, and the last that two bytes follow.
    let (Some(last), Some(followed)) = (src.len().checked_sub(STEP), src.len().checked_sub(STEP + 2)) else {
        return Err(NoRoom);
    };
    let start = src.as_ptr();
    let percent = token.splat(b'%');
    let mut place = decode_directly::<V, M>(token, src, room, in_slice);
    while place.at < src.len() {
        // The next step, one that starts a byte earlier where a single byte would follow it, or the last.
        let from = if place.at >= last { last } else { place.at.min(followed) };
        let shared = place.at - from;
        if shared > 0 {
            place.before = first_digit::<V, M>(token, src.get(from..).unwrap_or_default());
        }
        #[expect(unsafe_code, reason = "a vector load reads through a pointer")]
        // SAFETY: 32 bytes of `src` at least start here, since `from` is not past the last place for them.
        let bytes = unsafe { token.load_at(start.add(from)) };
        let ahead = if from == last {
            bytes.at_end()
        } else {
            #[expect(unsafe_code, reason = "a vector load reads through a pointer")]
            // SAFETY: two bytes follow those, since `from` is not past the last place that has them.
            let ahead = unsafe { token.load_at(start.add(from + 2)) };
            ahead
        };
        let percents = bytes.eq(percent).opaque();
        decode_last::<V, M>(&mut place, bytes, percents, ahead, shared, room, in_slice)?;
        place.at = from + STEP;
    }
    if M::STRICT && token.any_fault(place.faults) {
        return Ok(Err(first_fault(src)));
    }
    Ok(Ok(place.written))
}

/// [`decode_step`] near the end of the room or of the input.
///
/// Its output goes to `room` directly where 40 bytes of it are left. The stores may then reach eight bytes past the
/// output, and in a slice those get back what they held. A buffer would be read back by a copy whose loads lie across
/// its stores, and wait for them.
#[inline(always)]
fn decode_last<V: Wide, M: Mode>(
    place: &mut Place<V>,
    bytes: V,
    percents: V,
    ahead: V,
    shared: usize,
    room: &mut Room<'_>,
    in_slice: bool,
) -> Result<(), NoRoom> {
    let found = percents.mask();
    let mut rest = room.past(place.written);
    if let Some(mut slot) = rest.slot::<{ STEP + 8 }>() {
        let held = in_slice.then_some(*slot.0);
        #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
        // SAFETY: the slot has 40 bytes.
        let len = unsafe { decode_step::<V, M>(place, bytes, percents, found, ahead, shared, slot.start()) };
        if let Some(held) = held {
            // The eight bytes past the output get back what they held.
            let past = slot.0.get_mut(len..).and_then(<[MaybeUninit<u8>]>::first_chunk_mut::<8>);
            if let (Some(past), Some(held)) = (past, held.get(len..).and_then(<[MaybeUninit<u8>]>::first_chunk::<8>)) {
                *past = *held;
            }
        }
        place.written += len;
        return Ok(());
    }
    let mut buffer = [MaybeUninit::uninit(); STEP];
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    // SAFETY: the buffer has 32 bytes.
    let len = unsafe { decode_step::<V, M>(place, bytes, percents, found, ahead, shared, buffer.as_mut_ptr().cast()) };
    #[expect(unsafe_code, reason = "the kernel says how many bytes it wrote")]
    // SAFETY: the kernel wrote the first `len` bytes of the buffer.
    let output = unsafe { written_bytes(&buffer, len) };
    place.written = room.copy(place.written, output).ok_or(NoRoom)?;
    Ok(())
}

/// The steps of [`decode_steps`] whose output goes to `room` directly, and where they end.
#[inline(always)]
fn decode_directly<V: Wide, M: Mode>(token: V, src: &[u8], room: &mut Room<'_>, in_slice: bool) -> Place<V> {
    let mut place = Place {
        at: 0,
        written: 0,
        before: first_digit::<V, M>(token, src),
        carry: 0,
        faults: token.no_faults(),
    };
    // A step reads two bytes past its own, and stores up to eight bytes past its output. In a slice those must be
    // output yet to come, of which 24 more bytes of input give eight at least.
    let behind = if in_slice { 24 } else { 2 };
    let (Some(last), Some(last_room)) = (src.len().checked_sub(STEP + behind), room.len().checked_sub(STEP)) else {
        return place;
    };
    let percent = token.splat(b'%');
    let start = src.as_ptr();
    // Every store goes through this pointer, which a use of `room` itself would end.
    let (left, out) = (room.len(), room.start());
    // The `%` of the step before; no run starts with the first step.
    let mut previous = u32::MAX;
    // How many steps in a row had as many escapes as fit one, and for how many a run is tried. Input that starts with
    // three in a row starts a run. A short run costs more than it saves, so after one the next is tried later.
    let mut crowded = if starts_crowded(src) { RUN } else { 0 };
    let mut enough = RUN;
    loop {
        if V::ALONE && crowded >= enough {
            // A run starts with a `%`, behind the digits of the escape that the last step has cut.
            place.at += place.carry.count_ones() as usize;
            let rest = src.get(place.at..).unwrap_or_default();
            #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
            // SAFETY: the rest of the room is writable.
            let decoded = unsafe { decode_run::<V, M>(token, rest, out.add(place.written), left - place.written) };
            place.at += 3 * decoded;
            place.written += decoded;
            place.before = first_digit::<V, M>(token, src.get(place.at..).unwrap_or_default());
            place.carry = 0;
            previous = u32::MAX;
            crowded = 0;
            enough = if decoded < 64 { enough.saturating_mul(4) } else { RUN };
        }
        // The steps in a loop of their own, which keeps what the runs need out of its registers.
        let plain = loop {
            if place.at > last || place.written > last_room {
                break false;
            }
            #[expect(unsafe_code, reason = "a vector load reads through a pointer")]
            // SAFETY: two bytes of `src` at least lie behind the 32 from here, since `at` is not past the last place
            // for them.
            let bytes = unsafe { token.load_at(start.add(place.at)) };
            let percents = bytes.eq(percent).opaque();
            let found = percents.mask();
            if found | previous == 0 {
                break true;
            }
            previous = found;
            #[expect(unsafe_code, reason = "a vector load reads through a pointer")]
            // SAFETY: as above.
            let ahead = unsafe { token.load_at(start.add(place.at + 2)) };
            let written = place.written;
            #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
            // SAFETY: 32 bytes of the room are left, since `written` is not past the last place for them.
            let len = unsafe { decode_step::<V, M>(&mut place, bytes, percents, found, ahead, 0, out.add(written)) };
            place.written += len;
            place.at += STEP;
            if V::ALONE {
                // Where there is nothing but escapes, ten or eleven of them start in a step.
                crowded = if len <= 11 { crowded + 1 } else { 0 };
                if crowded >= enough {
                    break false;
                }
            }
        };
        if plain {
            // Without the two bytes that no step takes.
            let rest = src.get(place.at..src.len() - 2).unwrap_or_default();
            #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
            // SAFETY: the rest of the room is writable, 32 bytes at least.
            let copied = unsafe { copy_run::<V, M>(token, rest, percent, out.add(place.written), left - place.written) };
            place.at += copied;
            place.written += copied;
            place.before = first_digit::<V, M>(token, src.get(place.at..).unwrap_or_default());
            previous = u32::MAX;
        } else if crowded < enough || !V::ALONE {
            return place;
        }
    }
}

/// Whether the first three escapes of `src` follow one another. Their digits are not looked at.
#[inline(always)]
fn starts_crowded(src: &[u8]) -> bool {
    const PERCENTS: u64 = u64::from_le_bytes([b'%', 0, 0, b'%', 0, 0, b'%', 0]);
    const PLACES: u64 = u64::from_le_bytes([0xFF, 0, 0, 0xFF, 0, 0, 0xFF, 0]);
    src.first_chunk::<8>().is_some_and(|word| u64::from_le_bytes(*word) & PLACES == PERCENTS)
}

/// Decodes the escapes at the start of `rest` that follow one another to `out`, eight or sixteen at a time, and returns
/// how many. It leaves a `%` that starts none to its caller.
///
/// # Safety
///
/// `left` bytes from `out` on are writable.
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
#[inline(always)]
unsafe fn decode_run<V: Wide, M: Mode>(token: V, rest: &[u8], out: *mut u8, left: usize) -> usize {
    let most = (rest.len() / 3).min(left);
    let from = rest.as_ptr();
    let mut done = 0;
    for octets in [16, 8] {
        while most - done >= octets {
            // SAFETY: `rest` has three bytes for each of the `most` escapes, of which these are left, and one byte for
            // each is writable.
            let alone = unsafe { token.decode_alone(from.add(3 * done), octets, M::CHECKS, out.add(done)) };
            if !alone {
                break;
            }
            done += octets;
        }
    }
    done
}

/// The digit of the second byte of `rest` in every lane.
#[inline(always)]
fn first_digit<V: Wide, M: Mode>(token: V, rest: &[u8]) -> V {
    token.splat(rest.get(1).copied().unwrap_or_default()).digit(M::CHECKS)
}

/// `bytes` with a space for every `+` where the mode says so.
#[inline(always)]
fn literals<V: Wide, M: Mode>(bytes: V) -> V {
    if M::PLUS {
        bytes.xor(bytes.eq(bytes.splat(b'+')).and(bytes.splat(b'+' ^ b' ')))
    } else {
        bytes
    }
}

/// Writes the first step of `rest`, which has no `%`, to `out`, and the blocks of 64 bytes after it that have none, as
/// far as `left` bytes last, and returns how many bytes that is.
///
/// # Safety
///
/// `left` bytes from `out` on are writable, 32 at least.
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
#[inline(always)]
unsafe fn copy_run<V: Wide, M: Mode>(token: V, rest: &[u8], percent: V, out: *mut u8, left: usize) -> usize {
    let Some((step, rest)) = rest.split_first_chunk::<STEP>() else {
        return 0;
    };
    // SAFETY: 32 bytes are writable.
    unsafe {
        literals::<V, M>(token.load(step)).store(out);
    }
    let mut copied = STEP;
    for [first, second] in rest.as_chunks::<STEP>().0.as_chunks::<2>().0 {
        let (first, second) = (token.load(first), token.load(second));
        if copied + 2 * STEP > left || first.eq(percent).or(second.eq(percent)).any() {
            break;
        }
        // SAFETY: 64 bytes more than those copied are writable.
        unsafe {
            literals::<V, M>(first).store(out.add(copied));
        }
        // SAFETY: as above, the second half of the 64 bytes.
        unsafe {
            literals::<V, M>(second).store(out.add(copied + STEP));
        }
        copied += 2 * STEP;
    }
    copied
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

    /// Writes the lanes that `dropped` does not mark to `out` in order, decoded, and returns how many: the two halves
    /// of a single vector of sixteen lanes as one store when `joined` says so.
    #[inline(always)]
    fn compact<M: Mode, const ROOM: usize>(&self, token: V, escapes: &[V; W], mut dropped: u64, joined: bool, out: &mut [u8; ROOM]) -> usize {
        // No caller has less, which a decoder of sixteen lanes compiled for the numbers of vectors of 32 would.
        if ROOM < W * V::LANES {
            return 0;
        }
        if W * V::LANES == 16
            && joined
            && let Some(out) = out.first_chunk_mut::<16>()
        {
            let lanes = self.decoded::<M>(token, escapes, 0).sixteen(0);
            let [first, last, ..] = dropped.to_le_bytes();
            return joined_halves(lanes, [first, last], out);
        }
        let start = out.as_mut_ptr();
        let mut len = 0;
        for k in 0..W {
            let wide = self.decoded::<M>(token, escapes, k);
            for sixteen in 0..V::LANES / 16 {
                let [first, last, ..] = dropped.to_le_bytes();
                dropped >>= 16;
                #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
                // SAFETY: `out` has sixteen bytes for each of the vectors, and those before this one gave sixteen at
                // most.
                let more = unsafe { wide.sixteen(sixteen).compact([first, last], start.add(len)) };
                len += more;
            }
        }
        len
    }
}

/// Writes the lanes that `dropped`, the masks of the two halves, does not mark to `out` in order and zeros after them,
/// in one store, and returns how many there are.
#[inline(always)]
fn joined_halves<V: Expand + Compact>(lanes: V, dropped: [u8; 2], out: &mut [u8; 16]) -> usize {
    let (lanes, [count, more]) = (lanes.pick(lanes.compaction(dropped)), dropped.map(kept_of));
    let front = lanes.halves(lanes.splat(0)).0;
    match RISE.get(16 - count.min(16)..).and_then(<[u8]>::first_chunk::<16>) {
        Some(rise) => front.or(lanes.halves(lanes.splat(0)).1.pick(lanes.load(rise))).store(out),
        None => front.store(out),
    }
    count + more
}

/// The first fault of a block in a strict mode, whose `%` lanes are `found` and of which `no_digits` hold no digit: the
/// position of the `%`.
#[inline(always)]
const fn fault(found: u64, no_digits: u64) -> Option<usize> {
    let second = found << 2;
    let faults = (found << 1 | second) & no_digits;
    if faults == 0 {
        return None;
    }
    // The byte belongs to the `%` two bytes back when there is one, and else to the one before it.
    let at = faults.trailing_zeros() as usize;
    Some(at - if second >> at & 1 == 0 { 1 } else { 2 })
}

/// The lanes of `vectors` that decoding in mode `M` stops at, as one mask.
#[inline(always)]
fn stops<V: Vector, M: Mode, const W: usize>(mut vectors: [V; W]) -> u64 {
    for lanes in &mut vectors {
        // [`Block::escapes`] makes the compare for a `%` again. As it is, both are one, and the compiler takes two
        // sixteens in one vector where it can. The lanes of [`stop_lanes`] would be a second copy.
        *lanes = if M::PLUS { stop_lanes::<V, M>(*lanes) } else { lanes.eq(lanes.splat(b'%')) };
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
        && let Some(at) = fault(found, block.no_digits)
    {
        return Ok(finish.fault(at));
    }
    let mut out = [0u8; ROOM];
    let len = block.compact::<M, ROOM>(token, &escapes, found << 1 | found << 2, F::IN_SLICE, &mut out);
    // Every lane past the input is kept, unless the input breaks the precondition of the mode that checks nothing: the
    // length then wraps past `out`, where a subtraction would panic in a debug build.
    Ok(finish.output(&out, len.wrapping_sub(padding)))
}
