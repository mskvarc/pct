//! Room for output that may not be initialised yet: the rest of a caller's slice, or the spare capacity of a vector,
//! which no kernel then has to see zeroed first.

use crate::scan::copy_into;
#[cfg(feature = "alloc")]
use alloc::vec::Vec;
use core::{mem::MaybeUninit, slice};

/// The most that a kernel stores past the end of an output: it stores up to 32 bytes for eight bytes of input, whatever
/// their output has, and that is eight bytes at least. Short input is filled up with zeros, whose output counts as
/// output here.
pub(crate) const SLACK: usize = 24;

/// Bytes to write output to. Nothing reads them here, and only initialised bytes are ever written, so that the bytes of
/// a caller's slice stay initialised.
pub(crate) struct Room<'a>(&'a mut [MaybeUninit<u8>]);

impl<'a> Room<'a> {
    /// The bytes of `out`.
    #[inline]
    pub(crate) const fn of(out: &'a mut [u8]) -> Room<'a> {
        let (start, len) = (out.as_mut_ptr(), out.len());
        #[expect(unsafe_code, reason = "initialised bytes as bytes that may not be")]
        // SAFETY: the pointer and the length are those of a slice borrowed for `'a`, and `MaybeUninit<u8>` has the
        // layout of `u8`. The bytes stay initialised, since a `Room` writes initialised ones alone and gives the slice
        // to nobody.
        let bytes = unsafe { slice::from_raw_parts_mut(start.cast::<MaybeUninit<u8>>(), len) };
        Room(bytes)
    }

    /// The bytes that `out` has allocated past its length.
    #[cfg(feature = "alloc")]
    #[inline]
    pub(crate) fn spare(out: &'a mut Vec<u8>) -> Room<'a> {
        Room(out.spare_capacity_mut())
    }

    /// The bytes of `buffer`.
    #[inline]
    pub(crate) const fn buffer(buffer: &'a mut [MaybeUninit<u8>]) -> Room<'a> {
        Room(buffer)
    }

    /// The first `N` bytes, or `None` when there are fewer.
    #[inline]
    pub(crate) fn slot<const N: usize>(&mut self) -> Option<Slot<'_, N>> {
        self.0.first_chunk_mut().map(Slot)
    }

    /// How many bytes there are.
    #[inline]
    pub(crate) const fn len(&self) -> usize {
        self.0.len()
    }

    /// The bytes from `at` on.
    #[inline]
    pub(crate) fn past(&mut self, at: usize) -> Room<'_> {
        Room(self.0.get_mut(at..).unwrap_or_default())
    }

    /// Where the first byte is, for the stores of a kernel that keeps within [`len`](Room::len) bytes of it and writes
    /// initialised bytes.
    #[inline]
    pub(crate) const fn start(&mut self) -> *mut u8 {
        self.0.as_mut_ptr().cast()
    }

    /// Writes `bytes` at `at`, and says whether there is room for them.
    #[inline]
    pub(crate) fn word<const N: usize>(&mut self, at: usize, bytes: &[u8; N]) -> bool {
        match (
            self.0.get_mut(at..).and_then(<[MaybeUninit<u8>]>::first_chunk_mut::<N>),
            initialised(bytes).first_chunk::<N>(),
        ) {
            (Some(slot), Some(bytes)) => {
                *slot = *bytes;
                true
            }
            _ => false,
        }
    }

    /// Copies `bytes` to `at` and gives the end, or `None` when they do not fit.
    #[inline]
    pub(crate) fn copy(&mut self, at: usize, bytes: &[u8]) -> Option<usize> {
        if bytes.len() > self.len().checked_sub(at)? {
            return None;
        }
        Some(copy_into(self.0, at, initialised(bytes)))
    }
}

/// A [`Room`] of `N` bytes, whose size a kernel need not ask for. The bytes are open to the kernels alone, which write
/// only initialised ones or what was there.
pub(crate) struct Slot<'a, const N: usize>(pub(super) &'a mut [MaybeUninit<u8>; N]);

impl<'a, const N: usize> Slot<'a, N> {
    /// The bytes of `buffer`.
    #[inline]
    pub(crate) const fn of(buffer: &'a mut [MaybeUninit<u8>; N]) -> Slot<'a, N> {
        Slot(buffer)
    }

    /// The same bytes as a [`Room`].
    #[inline]
    pub(crate) const fn room(&mut self) -> Room<'_> {
        Room(self.0)
    }

    /// Where the first byte is, as [`Room::start`] says.
    #[inline]
    pub(crate) const fn start(&mut self) -> *mut u8 {
        self.0.as_mut_ptr().cast()
    }
}

/// `bytes` as bytes that need not be initialised, for a copy to such.
#[inline]
pub(crate) const fn initialised(bytes: &[u8]) -> &[MaybeUninit<u8>] {
    #[expect(unsafe_code, reason = "initialised bytes as bytes that may not be")]
    // SAFETY: the pointer and the length are those of a borrowed slice, `MaybeUninit<u8>` has the layout of `u8`, and
    // nothing is written through a shared slice.
    let bytes = unsafe { slice::from_raw_parts(bytes.as_ptr().cast::<MaybeUninit<u8>>(), bytes.len()) };
    bytes
}

#[cfg(test)]
mod tests {
    use crate::scan::{Room, Slot, room::initialised};
    use core::mem::MaybeUninit;

    #[test]
    fn a_room_takes_what_fits_and_leaves_the_rest_alone() {
        let mut bytes = [0xA5; 8];
        let mut room = Room::of(&mut bytes);
        assert_eq!(room.len(), 8);
        // At the very end, a byte too far, and past the end.
        assert!(room.word(4, b"abcd") && !room.word(5, b"wxyz") && !room.word(9, b"w"));
        assert_eq!(
            (room.copy(1, b"12"), room.copy(8, b""), room.copy(7, b"34"), room.copy(9, b"")),
            (Some(3), Some(8), None, None)
        );
        assert_eq!((room.past(3).len(), room.past(8).len(), room.past(9).len()), (5, 0, 0));
        assert!(room.slot::<8>().is_some() && room.slot::<9>().is_none());
        assert_eq!(&bytes, b"\xA512\xA5abcd");
    }

    #[test]
    fn a_slot_is_the_room_of_its_size() {
        let mut buffer = [MaybeUninit::uninit(); 4];
        let mut slot = Slot::of(&mut buffer);
        assert_eq!(
            (slot.room().len(), slot.room().copy(0, b"abcd"), slot.room().copy(0, b"abcde")),
            (4, Some(4), None)
        );
        assert_eq!(initialised(b"abc").len(), 3);
    }
}
