//! Hashing a byte stream so that equal streams reach the `Hasher` in identical calls.
//!
//! A per-call hasher such as `FxHasher` mixes each `write` separately, so two equal streams cut at different places
//! hash differently. The stream is therefore cut into 128-byte chunks whose boundaries depend only on the position in
//! the stream. So that no stream hashes like a prefix of another, a stream of text ends with `0xFF`, which UTF-8 never
//! holds, as `str` does, and a stream of octets, which may hold `0xFF`, starts with its length, as `[u8]` does.

use core::hash::Hasher;

/// The size of the chunks a stream reaches the hasher in.
pub(crate) const CHUNK: usize = 128;

/// A byte stream on its way to a hasher.
pub(crate) struct ChunkedHasher<'h, H: Hasher> {
    /// The hasher that receives the length, each whole chunk and the terminator.
    hasher: &'h mut H,
    /// The bytes of the current chunk.
    chunk: [u8; CHUNK],
    /// How many bytes of the current chunk are filled.
    len: usize,
    /// Whether the stream ends with `0xFF`: a stream of text does, and a stream of octets starts with its length.
    terminated: bool,
}

impl<'h, H: Hasher> ChunkedHasher<'h, H> {
    /// An empty stream of UTF-8 text into `hasher`, which ends with `0xFF`.
    pub(crate) const fn text(hasher: &'h mut H) -> ChunkedHasher<'h, H> {
        ChunkedHasher {
            hasher,
            chunk: [0; CHUNK],
            len: 0,
            terminated: true,
        }
    }

    /// An empty stream of `len` octets into `hasher`, which starts with `len`: an octet may be `0xFF`, so a terminator
    /// would not keep `[a, b]` apart from `[a ++ b, ""]` when keys are hashed in a row.
    pub(crate) fn octets(hasher: &'h mut H, len: usize) -> ChunkedHasher<'h, H> {
        hasher.write_usize(len);
        ChunkedHasher {
            hasher,
            chunk: [0; CHUNK],
            len: 0,
            terminated: false,
        }
    }

    /// Appends `bytes`.
    pub(crate) fn write(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let take = (CHUNK - self.len).min(bytes.len());
            let (head, tail) = bytes.split_at_checked(take).unwrap_or((bytes, &[]));
            if let Some(slot) = self.chunk.get_mut(self.len..self.len + take) {
                slot.copy_from_slice(head);
            }
            self.len += take;
            bytes = tail;
            if self.len == CHUNK {
                self.hasher.write(&self.chunk);
                self.len = 0;
            }
        }
    }

    /// Appends every byte of `bytes`.
    pub(crate) fn extend(&mut self, bytes: impl Iterator<Item = u8>) {
        for byte in bytes {
            self.write(&[byte]);
        }
    }

    /// Writes the last, possibly empty, chunk, and the terminator of a stream of text.
    pub(crate) fn finish(self) {
        self.hasher.write(self.chunk.get(..self.len).unwrap_or_default());
        if self.terminated {
            self.hasher.write_u8(0xFF);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::equivalence::chunked_hasher::ChunkedHasher;
    use std::{
        hash::{DefaultHasher, Hasher},
        vec::Vec,
    };

    /// A hasher that records every call.
    #[derive(Default)]
    struct Calls(Vec<Vec<u8>>);

    impl Hasher for Calls {
        fn finish(&self) -> u64 {
            0
        }

        fn write(&mut self, bytes: &[u8]) {
            self.0.push(bytes.to_vec());
        }
    }

    #[test]
    fn equal_streams_cut_differently_make_identical_calls() {
        let stream: Vec<u8> = (0..300u32).map(|n| u8::try_from(n % 251).unwrap()).collect();
        let mut whole = Calls::default();
        let mut hasher = ChunkedHasher::text(&mut whole);
        hasher.write(&stream);
        hasher.finish();
        let mut pieces = Calls::default();
        let mut hasher = ChunkedHasher::text(&mut pieces);
        hasher.write(&stream[..7]);
        hasher.extend(stream[7..200].iter().copied());
        hasher.write(&stream[200..]);
        hasher.finish();
        assert_eq!(whole.0, pieces.0);
        assert_eq!(whole.0.iter().map(Vec::len).collect::<Vec<_>>(), [128, 128, 44, 1]);
    }

    #[test]
    fn a_stream_does_not_hash_like_its_prefix() {
        let hash = |bytes: &[u8]| {
            let mut state = DefaultHasher::new();
            let mut hasher = ChunkedHasher::text(&mut state);
            hasher.write(bytes);
            hasher.finish();
            state.finish()
        };
        assert_ne!(hash(b""), hash(b"\xFF"));
        assert_ne!(hash(&[7; 128]), hash(&[7; 129]));
    }

    #[test]
    fn octets_in_a_row_do_not_hash_like_other_octets_in_a_row() {
        let hash = |streams: &[&[u8]]| {
            let mut state = DefaultHasher::new();
            for &bytes in streams {
                let mut hasher = ChunkedHasher::octets(&mut state, bytes.len());
                hasher.write(bytes);
                hasher.finish();
            }
            state.finish()
        };
        assert_ne!(hash(&[b"x", b"\xFF"]), hash(&[b"x\xFF", b""]));
        assert_ne!(hash(&[b"\xFF\xFF", b"\xFF"]), hash(&[b"\xFF", b"\xFF\xFF"]));
        assert_eq!(hash(&[b"x\xFF", b""]), hash(&[b"x\xFF", b""]));
    }
}
