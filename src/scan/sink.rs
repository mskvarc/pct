//! A caller's slice as the end of an output, which can run out of room, and the short copies that fill it.

use crate::scan::Room;

/// Copies `bytes` into `out` from `at` and returns the end, or `at` unchanged when they do not fit. Up to 64 bytes
/// are copied as two words or vectors that overlap, since a call to `memcpy` for each escape costs more than the copy,
/// and more by `memcpy`. The bytes are of any type of one byte, so that they may also be ones that are not initialised.
#[inline]
pub(crate) fn copy_into<T: Copy>(out: &mut [T], at: usize, bytes: &[T]) -> usize {
    let Some(slot) = out.get_mut(at..at + bytes.len()) else {
        return at;
    };
    match bytes.len() {
        ..16 => copy_short(slot, bytes),
        16..=32 => copy_ends::<T, 16>(slot, bytes),
        33..=64 => copy_ends::<T, 32>(slot, bytes),
        _ => slot.copy_from_slice(bytes),
    }
    at + bytes.len()
}

/// Copies `bytes`, shorter than 16 bytes, into `slot`, of the same length: two words of eight, four or two bytes that
/// overlap, or the one byte. A loop of bytes compiles to a call to `memcpy`, which costs more than this.
#[inline]
pub(crate) const fn copy_short<T: Copy>(slot: &mut [T], bytes: &[T]) {
    match bytes.len() {
        8.. => copy_ends::<T, 8>(slot, bytes),
        4..8 => copy_ends::<T, 4>(slot, bytes),
        2..4 => copy_ends::<T, 2>(slot, bytes),
        _ => copy_ends::<T, 1>(slot, bytes),
    }
}

/// Copies the first and the last `N` of `bytes` to the same places of `slot`, of the same length: all of them where
/// there are `N` to `2 * N`, and nothing where there are fewer.
#[inline]
pub(crate) const fn copy_ends<T: Copy, const N: usize>(slot: &mut [T], bytes: &[T]) {
    if let (Some(&first), Some(&last)) = (bytes.first_chunk::<N>(), bytes.last_chunk::<N>()) {
        if let Some(to) = slot.first_chunk_mut::<N>() {
            *to = first;
        }
        if let Some(to) = slot.last_chunk_mut::<N>() {
            *to = last;
        }
    }
}

/// Room for an output, such as a caller's slice, filled from the start.
pub(crate) struct SliceSink<'a> {
    /// The room, of which the first `len` bytes are written.
    out: Room<'a>,
    /// How many bytes are filled.
    len: usize,
}

/// Bytes that did not fit into a [`SliceSink`].
pub(crate) struct NoRoom;

impl<'a> SliceSink<'a> {
    /// An empty sink over `out`.
    #[inline]
    pub(crate) const fn new(out: &'a mut [u8]) -> SliceSink<'a> {
        SliceSink::over(Room::of(out))
    }

    /// An empty sink over `room`.
    #[inline]
    pub(crate) const fn over(room: Room<'a>) -> SliceSink<'a> {
        SliceSink { out: room, len: 0 }
    }

    /// How many bytes are filled.
    #[inline]
    pub(crate) const fn len(&self) -> usize {
        self.len
    }

    /// The bytes not yet filled, for a writer that then counts what it wrote with [`advance`](SliceSink::advance).
    #[inline]
    pub(crate) fn room(&mut self) -> Room<'_> {
        self.out.past(self.len)
    }

    /// Counts `len` more bytes of the room as filled.
    ///
    /// # Safety
    ///
    /// They were written: a decoding into a vector takes [`len`](SliceSink::len) for the length of the vector.
    #[expect(unsafe_code, reason = "the bytes may not be initialised")]
    #[inline]
    pub(crate) unsafe fn advance(&mut self, len: usize) {
        self.len = (self.len + len).min(self.out.len());
    }

    /// Appends `bytes`.
    #[inline]
    pub(crate) fn put(&mut self, bytes: &[u8]) -> Result<(), NoRoom> {
        self.len = self.out.copy(self.len, bytes).ok_or(NoRoom)?;
        Ok(())
    }

    /// Appends `byte`.
    #[inline]
    pub(crate) fn push(&mut self, byte: u8) -> Result<(), NoRoom> {
        if !self.out.word(self.len, &[byte]) {
            return Err(NoRoom);
        }
        self.len += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::scan::SliceSink;

    #[test]
    fn a_slice_sink_refuses_what_does_not_fit_and_keeps_what_did() {
        let mut out = [0u8; 4];
        let mut sink = SliceSink::new(&mut out);
        assert!(sink.put(b"abc").is_ok());
        assert!(sink.put(b"de").is_err());
        assert!(sink.push(b'd').is_ok());
        assert!(sink.push(b'e').is_err());
        assert_eq!(sink.len(), 4);
        assert_eq!(&out, b"abcd");
    }
}
