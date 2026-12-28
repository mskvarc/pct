//! The kernels of the SSE2 level, for CPUs without the byte shuffle that the kernels of the other levels look classes
//! up with, spell escapes with and compact with.
//!
//! In their place, compares find the bytes that need a closer look as a mask, each of those is looked at by itself, and
//! the bytes between them move by copies of a fixed length: a block of the input goes to the output whole, and after
//! each change what follows it goes there again, to where the change has moved it. Every copy but the last is partly
//! overwritten, and the lengths of the runs between changes cost no branch that depends on them.
#![expect(clippy::inline_always, reason = "the kernels must inline into the function compiled with SSE2")]

#[cfg(target_arch = "x86")]
use core::arch::x86::__m128i;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::__m128i;
use core::{mem::MaybeUninit, ptr};

pub(super) mod class;
pub(super) mod decode;
pub(super) mod encode;

/// The bytes that the kernels of long input take a step.
const BLOCK: usize = 64;

/// Copies `N` bytes, a multiple of sixteen, by vectors: a copy of the core library may take eight bytes at a time, as
/// the compiler sees fit for the CPUs of the target. The bytes need not be initialised.
///
/// # Safety
///
/// `N` bytes from `from` on are readable, `N` from `to` on are writable, and the two do not overlap.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that reads and writes through pointers")]
unsafe fn copy<const N: usize>(from: *const u8, to: *mut u8) {
    const { assert!(N.is_multiple_of(16), "the copy takes whole vectors") };
    for n in 0..N / 16 {
        // SAFETY: the caller's promise covers this part of the bytes, the vector may hold bytes that are not
        // initialised, and the read needs no alignment.
        let sixteen = unsafe { from.add(16 * n).cast::<MaybeUninit<__m128i>>().read_unaligned() };
        // SAFETY: as above, for the write.
        unsafe {
            to.add(16 * n).cast::<MaybeUninit<__m128i>>().write_unaligned(sixteen);
        }
    }
}

/// Copies `N` bytes, a word or a vector of them.
///
/// # Safety
///
/// As for [`copy`].
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that reads and writes through pointers")]
const unsafe fn copy_piece<const N: usize>(from: *const u8, to: *mut u8) {
    // SAFETY: the caller's promise is the same, and bytes need no alignment.
    unsafe {
        ptr::copy_nonoverlapping(from, to, N);
    }
}

/// Input of four to eight bytes in order in one word, with zeros past its end: the last four moved to where the first
/// four end. `None` for any other length.
#[inline(always)]
fn one_word(src: &[u8]) -> Option<u64> {
    match (src.len(), src.first_chunk::<4>(), src.last_chunk::<4>()) {
        (4..=8, Some(first), Some(last)) => Some(u64::from(u32::from_le_bytes(*first)) | u64::from(u32::from_le_bytes(*last)) << (8 * (src.len() - 4))),
        _ => None,
    }
}
