//! The decoder of the SSE2 level. SSE2 has no shuffle to compact with, so its vectors only find the `%` bytes of each
//! 64-byte block, and the bytes move by copies.
#![expect(clippy::inline_always, reason = "the kernel must inline into the function compiled with SSE2")]

use crate::{
    hex,
    scan::{
        NoRoom,
        SliceSink,
        copy_into,
        mode::Valid,
        scalar,
        simd::{
            validator::{Marked, block_mask},
            vector::Vector,
        },
    },
};

/// Decodes the block `block` of `src`, which starts at `start` and whose escapes are all valid and start at the bits of
/// `escapes`, from its byte `cursor` on into `out`. Returns where it ends in the block, past it when its last escape
/// ends in the next, and the length of the output.
///
/// A block dense with escapes is decoded a byte at a time, and a sparse one a run at a time. The lengths are locals:
/// kept in a sink, each run waited for the one before it to reach memory, and 4 KiB with one escape in twenty
/// characters took 1.4 times as long (the x86 measurement of 2026-12-22).
#[inline(always)]
fn decode_block(src: &[u8], start: usize, block: &[u8; 64], mut escapes: u64, mut cursor: usize, out: &mut [u8; 64]) -> (usize, usize) {
    /// The octet of the escape at `at`, whose digits a valid input has.
    #[inline(always)]
    fn octet(src: &[u8], at: usize) -> u8 {
        match src.get(at + 1..at + 3) {
            Some(&[hi, lo]) => hex::decode_valid(hi, lo),
            Some(_) | None => 0,
        }
    }
    let mut len = 0;
    if escapes.count_ones() > 8 {
        while let Some(&byte) = block.get(cursor) {
            let (byte, read) = if escapes >> cursor & 1 == 0 {
                (byte, 1)
            } else {
                (octet(src, start + cursor), 3)
            };
            if let Some(slot) = out.get_mut(len) {
                *slot = byte;
            }
            len += 1;
            cursor += read;
        }
        return (cursor, len);
    }
    while escapes != 0 {
        let at = escapes.trailing_zeros() as usize;
        escapes &= escapes - 1;
        // Only input that breaks the precondition has a `%` among the digits of an escape.
        if let Some(run) = block.get(cursor..at) {
            len = copy_into(out, len, run);
            if let Some(slot) = out.get_mut(len) {
                *slot = octet(src, start + at);
            }
            len += 1;
            cursor = at + 3;
        }
    }
    len = copy_into(out, len, block.get(cursor..).unwrap_or_default());
    (cursor.max(64), len)
}

/// Decodes `src`, whose escapes are all valid, into `out` and returns the length of the output.
///
/// Consecutive 64-byte blocks without `%` are copied in one piece, and [`decode_block`] decodes any other: into `out`
/// where that has 64 bytes of room, and through a buffer near its end.
#[inline(always)]
pub(super) fn decode<V: Vector>(token: V, src: &[u8], out: &mut [u8]) -> Result<usize, NoRoom> {
    let percent = token.splat(b'%');
    let (blocks, _) = src.as_chunks::<64>();
    let mut out = SliceSink::new(out);
    // Everything before `read` is decoded; the blocks without a `%` after it wait for the next one with a `%`.
    let mut read = 0;
    for (n, block) in blocks.iter().enumerate() {
        let start = n * 64;
        let escapes = block_mask(token, block, Marked::Equal(percent));
        if escapes == 0 {
            continue;
        }
        if let Some(literal) = src.get(read..start) {
            out.put(literal)?;
            read = start;
        }
        let cursor = read - start;
        let end = if let Some(room) = out.room().first_chunk_mut::<64>() {
            let (end, len) = decode_block(src, start, block, escapes, cursor, room);
            out.advance(len);
            end
        } else {
            let mut buffer = [0u8; 64];
            let (end, len) = decode_block(src, start, block, escapes, cursor, &mut buffer);
            out.put(buffer.get(..len).unwrap_or_default())?;
            end
        };
        read = start + end;
    }
    let done = out.len();
    let rest = scalar::decode::<Valid>(src.get(read..).unwrap_or_default(), out.room())?;
    // The mode of valid input reports no fault.
    Ok(done + rest.unwrap_or(0))
}
