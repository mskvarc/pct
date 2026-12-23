//! The escape check: every `%` is followed by two hex digits.
#![expect(clippy::inline_always, reason = "the kernels must inline into the functions compiled with each vector feature")]

use crate::scan::{
    SMALL,
    copy_into,
    mode::Valid,
    scalar,
    simd::{
        decoder::nothing_to_decode,
        load::two_eights,
        vector::{Vector, Words},
    },
};

/// Which bytes of a block a mask marks.
#[derive(Clone, Copy)]
pub(super) enum Marked<V> {
    /// The bytes equal to the byte the vector holds in every lane.
    Equal(V),
    /// The hex digits.
    Hex,
}

/// The lanes of `v` that `marked` names.
///
/// The test is a value rather than a closure, since a closure is not always inlined into the function compiled with
/// the vector feature, and every intrinsic in it then stays a call.
#[inline(always)]
fn marked_lanes<V: Vector>(v: V, marked: Marked<V>) -> V {
    match marked {
        Marked::Equal(needle) => v.eq(needle),
        Marked::Hex => v.hex(),
    }
}

/// One bit per byte of the 64-byte `block`: the bytes `marked` names, as one mask of all its vectors.
#[inline(always)]
pub(super) fn block_mask<V: Vector>(token: V, block: &[u8; 64], marked: Marked<V>) -> u64 {
    let (chunks, _) = V::split(block);
    if let (32, [first, second]) = (V::LANES, chunks) {
        return V::masks([marked_lanes(token.load(first), marked), marked_lanes(token.load(second), marked)]);
    }
    let mut lanes = [token; 4];
    for (lanes, chunk) in lanes.iter_mut().zip(chunks) {
        *lanes = marked_lanes(token.load(chunk), marked);
    }
    V::masks(lanes)
}

/// Whether the escapes of `bytes`, at most 32 of them, are known to be valid from the vectors that look for a `%`: true
/// for input without one, and for input of 8 to 16 bytes but 15 whose escapes are all valid. `false` says that the full
/// check has to answer.
///
/// Eight to fourteen bytes are two words that overlap by at least two bytes. An escape whose `%` is in the first six
/// bytes lies whole in the first word, and any other lies whole in the second or is cut by the end of the input, so
/// each is checked in the word that holds it and no lane is moved to where it was read from. Fifteen bytes overlap by
/// one, and an escape at the seventh byte would lie whole in neither.
#[inline(always)]
pub(crate) fn surely_valid<V: Words>(token: V, bytes: &[u8]) -> bool {
    // The very question of a decoding, first and for every length, so that the two are one where both are asked.
    if nothing_to_decode::<V, Valid>(token, bytes) {
        return true;
    }
    let (lanes, own) = if let (true, Some(whole)) = (bytes.len() == 16, bytes.first_chunk::<16>()) {
        (token.load(whole), 0xFFFF)
    } else if let (8..=14, Some(words)) = (bytes.len(), two_eights(token, bytes)) {
        (words, 0xFF3F)
    } else {
        return false;
    };
    let escapes = lanes.eq(token.splat(b'%')).mask() & own;
    (escapes << 1 | escapes << 2) & !lanes.hex().mask() == 0
}

/// Checks the escapes of `bytes`, at most 32 bytes, as [`validate`] does a block, with no loop and no copy: the masks
/// of `%` and of hex digits come from two vectors that overlap from seventeen bytes on, and below from one vector that
/// holds the input in order, two words of eight or four bytes shifted together. Input without a `%` is checked by one
/// mask. Fewer than four bytes, and more than 32, go to the scalar check.
#[inline(always)]
pub(crate) fn validate_short<V: Words>(token: V, bytes: &[u8]) -> Result<(), usize> {
    let len = bytes.len();
    let percent = token.splat(b'%');
    if let (17..=32, Some(first), Some(last)) = (len, bytes.first_chunk::<16>(), bytes.last_chunk::<16>()) {
        let (first, last) = (token.load(first), token.load(last));
        let escapes = first.eq(percent).mask() | last.eq(percent).mask() << (len - 16);
        // Input without a `%` skips the digit test.
        if escapes == 0 {
            return Ok(());
        }
        return faults(escapes, first.hex().mask() | last.hex().mask() << (len - 16));
    }
    // Up to sixteen bytes in order, with zeros after them: the last word moved up to where the first one ends.
    let lanes = if let (16, Some(whole)) = (len, bytes.first_chunk::<16>()) {
        token.load(whole)
    } else if let (8..=15, Some(first), Some(last)) = (len, bytes.first_chunk::<8>(), bytes.last_chunk::<8>()) {
        // Two shifts, since eight bytes shift all 64 bits out.
        token.words(u64::from_le_bytes(*first), u64::from_le_bytes(*last) >> (8 * (15 - len)) >> 8)
    } else if let (4..=7, Some(first), Some(last)) = (len, bytes.first_chunk::<4>(), bytes.last_chunk::<4>()) {
        token.words(
            u64::from(u32::from_le_bytes(*first)) | u64::from(u32::from_le_bytes(*last)) << (8 * (len - 4)),
            0,
        )
    } else {
        return validate_scalar(bytes);
    };
    let escapes = lanes.eq(percent).mask();
    if escapes == 0 {
        return Ok(());
    }
    faults(escapes, lanes.hex().mask())
}

/// Checks the escapes of `bytes`, 33 to 63 bytes, as [`validate_short`] does shorter input: one mask of the `%` bytes
/// and one of the hex digits, each from the whole vectors and from one that ends with the input and overlaps them.
/// Apart from the short kernel, so that its vectors cost the short path nothing.
#[inline(always)]
pub(crate) fn validate_medium<V: Vector>(token: V, bytes: &[u8]) -> Result<(), usize> {
    let len = bytes.len();
    let (Some(last), true) = (V::last(bytes), len < 64) else {
        return validate_scalar(bytes);
    };
    let (chunks, _) = V::split(bytes);
    let last = token.load(last);
    // The mask of the last vector sits above those of the others and moves to where its bytes are.
    if let (32, [first]) = (V::LANES, chunks) {
        let first = token.load(first);
        let percent = token.splat(b'%');
        let escapes = first.eq(percent).mask() | last.eq(percent).mask() << (len - 32);
        if escapes == 0 {
            return Ok(());
        }
        return faults(escapes, first.hex().mask() | last.hex().mask() << (len - 32));
    }
    let mut vectors = [token.splat(0), token.splat(0), token.splat(0), last];
    for (vector, chunk) in vectors.iter_mut().take(3).zip(chunks) {
        *vector = token.load(chunk);
    }
    let place = |mask: u64| mask & 0xFFFF_FFFF_FFFF | mask >> 48 << (len - 16);
    let (percent, mut percents) = (token.splat(b'%'), vectors);
    for lanes in &mut percents {
        *lanes = lanes.eq(percent);
    }
    let escapes = V::masks(percents);
    if escapes == 0 {
        return Ok(());
    }
    for lanes in &mut vectors {
        *lanes = lanes.hex();
    }
    faults(place(escapes), place(V::masks(vectors)))
}

/// The scalar check, for input the short and medium checks do not take: out of line, so that its loop costs their
/// registers nothing.
#[cold]
#[inline(never)]
fn validate_scalar(bytes: &[u8]) -> Result<(), usize> {
    if bytes.len() < SMALL {
        scalar::validate_short(bytes)
    } else {
        scalar::validate(bytes)
    }
}

/// The first fault of input shorter than 64 bytes whose `%` bytes and hex digits are the masks `escapes` and `digits`,
/// by the rule of [`validate`]. No digit lies past the input, so an escape cut by the end is a fault too.
#[inline(always)]
const fn faults(escapes: u64, digits: u64) -> Result<(), usize> {
    let first = escapes << 1;
    let second = escapes << 2;
    let faults = (first | second) & !digits;
    if faults == 0 {
        return Ok(());
    }
    let fault = faults.trailing_zeros() as usize;
    let back = if second >> fault & 1 == 0 { 1 } else { 2 };
    Err(fault - back)
}

/// Checks that every `%` of `bytes` is followed by two hex digits. The error is the position of the first `%` that is
/// not.
///
/// Each 64-byte block has the masks `P` (`%`) and `X` (hex digits). The bytes after a `%` are `E1 = P << 1` and
/// `E2 = P << 2`, carried into the next block, and `(E1 | E2) & !X` are faults, which also catches a `%` where a digit
/// belongs. Blocks without a `%` skip the digit test. The bytes after the last whole block are checked as one more
/// block, padded with zeros: a zero is no `%` and no digit, so an escape cut by the end of the input is a fault.
#[inline(always)]
pub(crate) fn validate<V: Vector>(token: V, bytes: &[u8]) -> Result<(), usize> {
    let percent = token.splat(b'%');
    let (blocks, tail) = bytes.as_chunks::<64>();
    let mut padded = [0u8; 64];
    copy_into(&mut padded, 0, tail);
    let mut previous = 0u64;
    // The padded block also ends an escape that the last whole block started, when there is no tail.
    for (n, block) in blocks.iter().chain([&padded]).enumerate() {
        let escapes = block_mask(token, block, Marked::Equal(percent));
        if escapes | previous >> 62 != 0 {
            let digits = block_mask(token, block, Marked::Hex);
            let first = escapes << 1 | previous >> 63;
            let second = escapes << 2 | previous >> 62;
            let faults = (first | second) & !digits;
            if faults != 0 {
                let fault = faults.trailing_zeros() as usize;
                // A faulty byte belongs to exactly one `%`: two bytes back when that is a `%`, else one byte back.
                let back = if second >> fault & 1 == 0 { 1 } else { 2 };
                return Err(n * 64 + fault - back);
            }
        }
        previous = escapes;
    }
    Ok(())
}
