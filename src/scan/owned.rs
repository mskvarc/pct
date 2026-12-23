//! Output in a buffer on the stack as a new vector or string. The scanners write short output into such a buffer, whose
//! size is a constant, and it is then copied whole and cut to the output.

use crate::scan::{HighBytes, room_for};
use alloc::{string::String, vec::Vec};

/// The capacity of the vector for an output copied from a buffer of `copied` bytes.
///
/// It does not depend on the output's length, so the allocator runs beside the decoding rather than after it, and
/// allocators round a size up to a multiple of sixteen in any case. The one of macOS takes 13.1 to 14.3 ns for 17 to 48
/// bytes, and 11.6 ns for 49 to 256, on an Apple M3 Max (the measurement of 2026-12-22), so Apple systems get 64 bytes
/// for those sizes.
const fn capacity(copied: usize) -> usize {
    if cfg!(target_vendor = "apple") && copied > 16 && copied < 64 {
        64
    } else {
        copied
    }
}

/// The first `len` bytes of `out` in a new vector, by a copy of a fixed length. A `len` past `out` is meaningless, from
/// input that breaks the precondition of the mode that checks nothing, and gives an empty one.
#[expect(clippy::inline_always, reason = "the copy is made with the vectors of the function around it")]
#[inline(always)]
pub(crate) fn new_vector<const ROOM: usize>(out: &[u8; ROOM], len: usize) -> Vec<u8> {
    // Asked before the allocation, so that the length is one value across its call.
    if len > ROOM {
        return Vec::new();
    }
    let mut octets = Vec::with_capacity(const { capacity(ROOM) });
    octets.extend_from_slice(out);
    octets.truncate(len);
    octets
}

/// The first `len` bytes of `out`, an output that is mostly much shorter than the buffer, in a new vector: of the
/// capacity `len`, or for up to 48 bytes of `len` rounded up to a multiple of sixteen, the size that allocators give
/// for `len` too.
///
/// The copy is then of a fixed length, where one of the exact length is a call to `memcpy`, and the size of the
/// allocation is predicted from the branch rather than waited for.
#[expect(clippy::inline_always, reason = "as for `new_vector`")]
#[inline(always)]
pub(crate) fn new_short_vector<const ROOM: usize>(out: &[u8; ROOM], len: usize) -> Vec<u8> {
    match (out.first_chunk::<16>(), out.first_chunk::<32>(), out.first_chunk::<48>()) {
        (Some(out), _, _) if len <= 16 => new_vector(out, len),
        (_, Some(out), _) if len <= 32 => new_vector(out, len),
        (_, _, Some(out)) if len <= 48 => new_vector(out, len),
        // At most sixteen bytes of input spell at most 48.
        _ if ROOM <= room_for(1) => Vec::new(),
        _ => out.get(..len).unwrap_or(out).to_vec(),
    }
}

/// `output`, what a backend wrote for a class that treats non-ASCII bytes as `high` says, as a string.
#[inline]
pub(crate) fn text_of(output: Vec<u8>, high: HighBytes) -> String {
    match high {
        HighBytes::Stop => {
            debug_assert!(output.is_ascii(), "the output of a class that stops at every non-ASCII byte holds {output:?}");
            #[expect(unsafe_code, reason = "text of ASCII bytes without the UTF-8 check that ASCII never fails")]
            // SAFETY: the callers pass the output of a class that stops at every non-ASCII byte: bytes the class passed,
            // escapes and `+`, all below 0x80, and every sequence of bytes below 0x80 is UTF-8.
            let text = unsafe { String::from_utf8_unchecked(output) };
            text
        }
        HighBytes::Pass => String::from_utf8(output).unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()),
    }
}
