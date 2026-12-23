//! A caller's slice as the end of an output, which can run out of room, and the short copies that fill it.

/// Copies `bytes` into `out` from `at` and returns the end, or `at` unchanged when they do not fit. Slices shorter than
/// 16 bytes are copied as two words that overlap, since a call to `memcpy` for each escape costs more than the copy,
/// and slices of 16 to 256 bytes as 16-byte chunks, the last overlapping the one before, since `memcpy` branches on the
/// length and those branches mispredict when lengths vary.
#[inline]
pub(crate) fn copy_into(out: &mut [u8], at: usize, bytes: &[u8]) -> usize {
    let Some(slot) = out.get_mut(at..at + bytes.len()) else {
        return at;
    };
    match bytes.last_chunk::<16>() {
        None => copy_short(slot, bytes),
        Some(last) if bytes.len() <= 256 => {
            let (chunks, _) = bytes.as_chunks::<16>();
            let (slots, _) = slot.as_chunks_mut::<16>();
            for (to, from) in slots.iter_mut().zip(chunks) {
                *to = *from;
            }
            if let Some(to) = slot.last_chunk_mut::<16>() {
                *to = *last;
            }
        }
        Some(_) => slot.copy_from_slice(bytes),
    }
    at + bytes.len()
}

/// Copies `bytes`, shorter than 16 bytes, into `slot`, of the same length: two words of eight, four or two bytes that
/// overlap, or the one byte. A loop of bytes compiles to a call to `memcpy`, which costs more than this.
#[inline]
const fn copy_short(slot: &mut [u8], bytes: &[u8]) {
    if let (Some(first), Some(last)) = (bytes.first_chunk::<8>(), bytes.last_chunk::<8>()) {
        let (first, last) = (*first, *last);
        if let Some(to) = slot.first_chunk_mut::<8>() {
            *to = first;
        }
        if let Some(to) = slot.last_chunk_mut::<8>() {
            *to = last;
        }
    } else if let (Some(first), Some(last)) = (bytes.first_chunk::<4>(), bytes.last_chunk::<4>()) {
        let (first, last) = (*first, *last);
        if let Some(to) = slot.first_chunk_mut::<4>() {
            *to = first;
        }
        if let Some(to) = slot.last_chunk_mut::<4>() {
            *to = last;
        }
    } else if let (Some(first), Some(last)) = (bytes.first_chunk::<2>(), bytes.last_chunk::<2>()) {
        let (first, last) = (*first, *last);
        if let Some(to) = slot.first_chunk_mut::<2>() {
            *to = first;
        }
        if let Some(to) = slot.last_chunk_mut::<2>() {
            *to = last;
        }
    } else if let (Some(&byte), Some(to)) = (bytes.first(), slot.first_mut()) {
        *to = byte;
    }
}

/// A caller's slice, filled from the start.
pub(crate) struct SliceSink<'a> {
    /// The caller's slice, of which the first `len` bytes are written.
    out: &'a mut [u8],
    /// How many bytes are filled.
    len: usize,
}

/// Bytes that did not fit into a [`SliceSink`].
pub(crate) struct NoRoom;

impl<'a> SliceSink<'a> {
    /// An empty sink over `out`.
    pub(crate) const fn new(out: &'a mut [u8]) -> SliceSink<'a> {
        SliceSink { out, len: 0 }
    }

    /// How many bytes are filled.
    pub(crate) const fn len(&self) -> usize {
        self.len
    }

    /// The bytes not yet filled, for a writer that then counts what it wrote with [`advance`](SliceSink::advance).
    pub(crate) fn room(&mut self) -> &mut [u8] {
        self.out.get_mut(self.len..).unwrap_or_default()
    }

    /// Counts `len` more bytes of the room as filled.
    pub(crate) fn advance(&mut self, len: usize) {
        self.len = (self.len + len).min(self.out.len());
    }

    /// Appends `bytes`.
    #[inline]
    pub(crate) fn put(&mut self, bytes: &[u8]) -> Result<(), NoRoom> {
        if bytes.len() > self.out.len().saturating_sub(self.len) {
            return Err(NoRoom);
        }
        self.len = copy_into(self.out, self.len, bytes);
        Ok(())
    }

    /// Appends `byte`.
    #[inline]
    pub(crate) fn push(&mut self, byte: u8) -> Result<(), NoRoom> {
        *self.out.get_mut(self.len).ok_or(NoRoom)? = byte;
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
