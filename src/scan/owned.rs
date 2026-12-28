//! Output in a buffer on the stack as a new vector. The scanners write short output into such a buffer, whose
//! size is a constant, and it is then copied whole and cut to the output.

use crate::scan::{room::initialised, room_for, written};
use alloc::vec::Vec;
use core::mem::MaybeUninit;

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
///
/// # Safety
///
/// The first `len` bytes of `out` are initialised, if it has that many.
#[expect(clippy::inline_always, reason = "the copy is made with the vectors of the function around it")]
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
pub(crate) unsafe fn written_vector<const ROOM: usize>(out: &[MaybeUninit<u8>; ROOM], len: usize) -> Vec<u8> {
    // Asked before the allocation, so that the length is one value across its call.
    if len > ROOM {
        return Vec::new();
    }
    let mut octets = Vec::with_capacity(const { capacity(ROOM) });
    if let Some(slot) = octets.spare_capacity_mut().first_chunk_mut::<ROOM>() {
        *slot = *out;
    }
    // SAFETY: the vector has the capacity for `ROOM` bytes, of which `len` are at most, and the caller says that these
    // are initialised in what was copied there.
    unsafe {
        octets.set_len(len);
    }
    octets
}

/// [`written_vector`] of a buffer that is initialised to its end.
#[expect(clippy::inline_always, reason = "as for `written_vector`")]
#[inline(always)]
pub(crate) fn new_vector<const ROOM: usize>(out: &[u8; ROOM], len: usize) -> Vec<u8> {
    let Some(out) = initialised(out).first_chunk::<ROOM>() else {
        return Vec::new();
    };
    #[expect(unsafe_code, reason = "a new vector of initialised bytes")]
    // SAFETY: every byte of `out` is initialised.
    unsafe {
        written_vector(out, len)
    }
}

/// The first `len` bytes of `out`, an output that is mostly much shorter than the buffer, in a new vector: of the
/// capacity `len`, or for up to 48 bytes of `len` rounded up to a multiple of sixteen, the size that allocators give
/// for `len` too.
///
/// The copy is then of a fixed length, where one of the exact length is a call to `memcpy`, and the size of the
/// allocation is predicted from the branch rather than waited for.
///
/// # Safety
///
/// The first `len` bytes of `out` are initialised, and it has that many.
#[expect(clippy::inline_always, reason = "as for `written_vector`")]
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
pub(crate) unsafe fn new_short_vector<const ROOM: usize>(out: &[MaybeUninit<u8>; ROOM], len: usize) -> Vec<u8> {
    match (out.first_chunk::<16>(), out.first_chunk::<32>(), out.first_chunk::<48>()) {
        // SAFETY: the caller says that the first `len` bytes are initialised.
        (Some(out), _, _) if len <= 16 => unsafe { written_vector(out, len) },
        // SAFETY: as above.
        (_, Some(out), _) if len <= 32 => unsafe { written_vector(out, len) },
        // SAFETY: as above.
        (_, _, Some(out)) if len <= 48 => unsafe { written_vector(out, len) },
        // At most sixteen bytes of input spell at most 48.
        _ if ROOM <= room_for(1) => Vec::new(),
        // SAFETY: as above.
        _ => unsafe { written(out, len) }.to_vec(),
    }
}
