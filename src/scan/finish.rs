//! What becomes of the output of a decoding: a caller's slice here, or the whole answer of `whole`, which needs an
//! allocator. Both stand behind one interface, so that a decoder exists once for both.

use crate::scan::{NoRoom, SMALL, SliceSink, copy_into};

/// What a decoder that writes into a slice gives: the length of the output, or in a strict mode the position of the
/// first `%` that starts no escape, or [`NoRoom`].
pub(crate) type Filled = Result<Result<usize, usize>, NoRoom>;

/// A decoder that writes into a slice: a function, or the operation of a vector.
///
/// A trait rather than a closure for the latter: its method is always inlined, where a closure may stay out of line,
/// compiled without the vector feature of the function around it, and every intrinsic in it is then a call.
pub(crate) trait InPlace {
    /// Decodes `src`, [`SMALL`] bytes or more, into `out`.
    fn decode(self, src: &[u8], out: &mut [u8]) -> Filled;
}

impl<D: FnOnce(&[u8], &mut [u8]) -> Filled> InPlace for D {
    #[inline]
    fn decode(self, src: &[u8], out: &mut [u8]) -> Filled {
        self(src, out)
    }
}

/// Where the output of a decoding goes, with the input it comes from.
pub(crate) trait Finish: Sized {
    /// The answer.
    type Answer;
    /// The input.
    fn src(&self) -> &[u8];
    /// The answer for input that nothing changes.
    fn unchanged(self) -> Self::Answer;
    /// The answer of a strict mode for input whose `%` at `at` starts no escape.
    fn fault(self, at: usize) -> Self::Answer;
    /// The answer whose output is the first `len` bytes of `out`, whose size is a constant so that a copy of it has a
    /// fixed length.
    fn output<const ROOM: usize>(self, out: &[u8; ROOM], len: usize) -> Self::Answer;
    /// The answer for input of [`SMALL`] bytes or more in which nothing changes before `first`: what comes before stays
    /// as it is, and `decoder` decodes the rest, which it gets with at least [`SMALL`] bytes.
    fn in_place<D: InPlace>(self, first: usize, decoder: D) -> Self::Answer;
}

/// `src` before `first`, a position with no change before it, and the rest from there, at least [`SMALL`] bytes of an
/// input that has them.
#[inline]
pub(crate) fn split_first(src: &[u8], first: usize) -> (&[u8], &[u8]) {
    src.split_at_checked(first.min(src.len().saturating_sub(SMALL))).unwrap_or((&[], src))
}

/// The start of a caller's slice.
pub(crate) struct Slice<'a, 'o> {
    /// The input.
    src: &'a [u8],
    /// Where the output goes.
    out: &'o mut [u8],
}

impl<'a, 'o> Slice<'a, 'o> {
    /// The output of `src` at the start of `out`.
    #[inline]
    pub(crate) const fn new(src: &'a [u8], out: &'o mut [u8]) -> Slice<'a, 'o> {
        Slice { src, out }
    }

    /// `output`, or [`NoRoom`] when it is longer than the slice.
    #[inline]
    fn filled(self, output: &[u8]) -> Filled {
        if output.len() > self.out.len() {
            return Err(NoRoom);
        }
        Ok(Ok(copy_into(self.out, 0, output)))
    }
}

#[expect(clippy::inline_always, reason = "the answer is built inside the function compiled with the vector feature")]
impl Finish for Slice<'_, '_> {
    type Answer = Filled;

    #[inline(always)]
    fn src(&self) -> &[u8] {
        self.src
    }

    #[inline(always)]
    fn unchanged(self) -> Filled {
        let src = self.src;
        self.filled(src)
    }

    #[inline(always)]
    fn fault(self, at: usize) -> Filled {
        Ok(Err(at))
    }

    #[inline(always)]
    fn output<const ROOM: usize>(self, out: &[u8; ROOM], len: usize) -> Filled {
        self.filled(out.get(..len).unwrap_or(out))
    }

    #[inline(always)]
    fn in_place<D: InPlace>(self, first: usize, decoder: D) -> Filled {
        let (head, rest) = split_first(self.src, first);
        let mut sink = SliceSink::new(self.out);
        sink.put(head)?;
        Ok(match decoder.decode(rest, sink.room())? {
            Ok(len) => Ok(head.len() + len),
            Err(at) => Err(head.len() + at),
        })
    }
}
