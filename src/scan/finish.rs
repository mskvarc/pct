//! What becomes of the output of a decoding: a caller's slice here, or the whole answer of `whole`, which needs an
//! allocator. Both stand behind one interface, so that a decoder exists once for both.

use crate::scan::{NoRoom, Room, SMALL, SliceSink};

/// What a decoder that writes into a slice gives: the length of the output, or in a strict mode the position of the
/// first `%` that starts no escape, or [`NoRoom`].
pub(crate) type Filled = Result<Result<usize, usize>, NoRoom>;

/// A decoder that writes into a slice: a function, or the operation of a vector.
///
/// A trait rather than a closure for the latter: its method is always inlined, where a closure may stay out of line,
/// compiled without the vector feature of the function around it, and every intrinsic in it is then a call.
pub(crate) trait InPlace {
    /// Decodes `src`, [`SMALL`] bytes or more, into `room`, whose bytes before the length it gives it has all written.
    fn decode(self, src: &[u8], room: &mut Room<'_>) -> Filled;
}

impl<D: FnOnce(&[u8], &mut Room<'_>) -> Filled> InPlace for D {
    #[inline]
    fn decode(self, src: &[u8], room: &mut Room<'_>) -> Filled {
        self(src, room)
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
    ///
    /// # Safety
    ///
    /// The length that `decoder` gives is that of bytes at the start of the room which it has all written.
    #[expect(unsafe_code, reason = "a vector takes the length that the decoder gives")]
    unsafe fn in_place<D: InPlace>(self, first: usize, decoder: D) -> Self::Answer;
}

/// `src` before `first`, a position with no change before it, and the rest from there, at least [`SMALL`] bytes of an
/// input that has them.
#[inline]
pub(crate) fn split_first(src: &[u8], first: usize) -> (&[u8], &[u8]) {
    src.split_at_checked(first.min(src.len().saturating_sub(SMALL))).unwrap_or((&[], src))
}

/// The start of a caller's slice, of which no byte past the output may change where it is `WHOLE`, or of other room.
pub(crate) struct Slice<'a, 'o, const WHOLE: bool> {
    /// The input.
    src: &'a [u8],
    /// Where the output goes.
    out: Room<'o>,
}

impl<'a, 'o, const WHOLE: bool> Slice<'a, 'o, WHOLE> {
    /// The output of `src` at the start of `out`.
    #[inline]
    pub(crate) const fn new(src: &'a [u8], out: Room<'o>) -> Slice<'a, 'o, WHOLE> {
        Slice { src, out }
    }

    /// `output`, or [`NoRoom`] when it is longer than the slice.
    #[inline]
    fn filled(mut self, output: &[u8]) -> Filled {
        if self.out.copy(0, output).is_none() {
            return Err(NoRoom);
        }
        Ok(Ok(output.len()))
    }
}

#[expect(clippy::inline_always, reason = "the answer is built inside the function compiled with the vector feature")]
impl<const WHOLE: bool> Finish for Slice<'_, '_, WHOLE> {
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
    fn output<const ROOM: usize>(mut self, out: &[u8; ROOM], len: usize) -> Filled {
        // A copy of a fixed length, where the bytes past the output may change and there is room for them.
        if !WHOLE && len <= ROOM && self.out.word(0, out) {
            return Ok(Ok(len));
        }
        self.filled(out.get(..len).unwrap_or(out))
    }

    #[expect(unsafe_code, reason = "a vector takes the length that the decoder gives")]
    #[inline(always)]
    unsafe fn in_place<D: InPlace>(self, first: usize, decoder: D) -> Filled {
        let (head, rest) = split_first(self.src, first);
        let mut sink = SliceSink::over(self.out);
        sink.put(head)?;
        Ok(match decoder.decode(rest, &mut sink.room())? {
            Ok(len) => Ok(head.len() + len),
            Err(at) => Err(head.len() + at),
        })
    }
}
