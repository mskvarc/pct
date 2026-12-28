//! Decoding a whole input into an answer that owns or borrows its octets, which needs an allocator.
//!
//! A decoding takes these steps:
//!
//! 1. [`decode`], inlined at its caller, answers for input that nothing changes, by far the most.
//! 2. Any other input goes to one of the two functions of its mode, [`DecodeWhole::small`] or [`DecodeWhole::long`],
//!    compiled once each.
//! 3. Those call the backend, which picks the level of the CPU and runs its decoder in one function compiled with that
//!    level's features, the allocation included.
//! 4. The decoder gives what it wrote to [`Whole`], which builds the answer.

use crate::{
    Error,
    ErrorKind,
    scan::{
        NoRoom,
        Room,
        SMALL,
        backend,
        decode_into,
        finish::{Finish, InPlace, split_first},
        mode::{Checked, Form, Lenient, Mode, Valid},
        owned::new_vector,
        scalar,
        short_and_unchanged,
    },
};
use alloc::{borrow::Cow, vec::Vec};
use core::marker::PhantomData;

/// A mode that decodes a whole input into an answer of its own.
///
/// Its functions have no type parameter, so each is compiled once, in this crate and out of line, and not again in every
/// crate that inlines [`decode`].
pub(crate) trait DecodeWhole: Mode {
    /// The answer: the octets, borrowed when nothing changes, and in a strict mode a fault instead.
    type Answer<'a>: Decoded<'a>;

    /// The answer for fewer than [`SMALL`] bytes.
    fn small(bytes: &[u8]) -> Self::Answer<'_>;

    /// The answer for [`SMALL`] bytes or more, in which nothing changes before `first`.
    fn long(bytes: &[u8], first: usize) -> Self::Answer<'_>;
}

/// The octets of a mode that reports no fault.
type Octets<'a> = Cow<'a, [u8]>;
/// The octets of a strict mode, or its fault.
type Strict<'a> = Result<Cow<'a, [u8]>, Error>;

/// Implements [`DecodeWhole`] for each mode with the answer named after it.
macro_rules! decode_whole {
    ($($mode:ident: $answer:ident),*) => {$(
        impl DecodeWhole for $mode {
            type Answer<'a> = $answer<'a>;

            #[inline(never)]
            fn small(bytes: &[u8]) -> $answer<'_> {
                backend::decode_small::<$mode, _>(Whole::new(bytes))
            }

            #[inline(never)]
            fn long(bytes: &[u8], first: usize) -> $answer<'_> {
                backend::decode_long::<$mode, _>(Whole::new(bytes), first)
            }
        }
    )*};
}
decode_whole!(Valid: Octets, Checked: Strict, Lenient: Octets, Form: Octets);

/// The position of the first change that decoding in mode `M` makes to `bytes`, or their length when it makes none. Out
/// of line, and one number, so that input that nothing changes costs its caller this call and nothing else.
#[inline(never)]
fn first_change_or_end<M: Mode>(bytes: &[u8]) -> usize {
    scalar::first_change::<M>(bytes).unwrap_or(bytes.len())
}

/// Decodes the whole of `bytes` in mode `M`.
#[expect(clippy::inline_always, reason = "the calls it saves are the point of it")]
#[inline(always)]
pub(crate) fn decode<M: DecodeWhole>(bytes: &[u8]) -> M::Answer<'_> {
    if short_and_unchanged::<M>(bytes) {
        return Decoded::unchanged(bytes);
    }
    if bytes.len() < SMALL {
        return backend::decode_here::<M>(bytes);
    }
    let first = first_change_or_end::<M>(bytes);
    if first == bytes.len() {
        Decoded::unchanged(bytes)
    } else {
        M::long(bytes, first)
    }
}

/// Decodes the whole of `bytes` in mode `M`, one that is not strict, to the end of `out`.
pub(crate) fn decode_onto<M: Mode>(bytes: &[u8], out: &mut Vec<u8>) {
    const { assert!(!M::STRICT, "a strict mode reports a fault, which this has no place for") };
    // No output is longer than its input, so there is room for any, and no other mode reports a fault.
    out.reserve(bytes.len());
    if let Ok(Ok(len)) = decode_into::<M, false>(bytes, Room::spare(out)) {
        debug_assert!(len <= out.capacity() - out.len(), "a room of fewer than {len} bytes was filled");
        #[expect(unsafe_code, reason = "the decoder wrote the bytes past the length of the vector")]
        // SAFETY: the decoder wrote the first `len` bytes of the room, which is the spare capacity.
        unsafe {
            out.set_len(out.len() + len);
        }
    }
}

/// What a decoder of a whole input answers: built where the decoding ends, so that no layer above it unpacks one result
/// to pack another.
pub(crate) trait Decoded<'a> {
    /// Nothing in `input` changes.
    fn unchanged(input: &'a [u8]) -> Self;
    /// The decoded octets.
    fn octets(octets: Vec<u8>) -> Self;
    /// The `%` at `at` starts no escape, which only a strict mode reports.
    fn fault(at: usize) -> Self;
    /// The answer in the form that holds any, for the tests.
    #[cfg(any(test, pct_fuzzing))]
    fn into_result(self) -> Result<Cow<'a, [u8]>, Error>;
}

impl<'a> Decoded<'a> for Cow<'a, [u8]> {
    #[inline]
    fn unchanged(input: &'a [u8]) -> Cow<'a, [u8]> {
        Cow::Borrowed(input)
    }

    #[inline]
    fn octets(octets: Vec<u8>) -> Cow<'a, [u8]> {
        Cow::Owned(octets)
    }

    // The modes that answer with a plain `Cow` are not strict, so they report no fault.
    #[inline]
    fn fault(_at: usize) -> Cow<'a, [u8]> {
        Cow::Borrowed(&[])
    }

    #[cfg(any(test, pct_fuzzing))]
    fn into_result(self) -> Result<Cow<'a, [u8]>, Error> {
        Ok(self)
    }
}

impl<'a> Decoded<'a> for Result<Cow<'a, [u8]>, Error> {
    #[inline]
    fn unchanged(input: &'a [u8]) -> Result<Cow<'a, [u8]>, Error> {
        Ok(Cow::Borrowed(input))
    }

    #[inline]
    fn octets(octets: Vec<u8>) -> Result<Cow<'a, [u8]>, Error> {
        Ok(Cow::Owned(octets))
    }

    #[inline]
    fn fault(at: usize) -> Result<Cow<'a, [u8]>, Error> {
        Err(Error::new(ErrorKind::InvalidEscape, at))
    }

    #[cfg(any(test, pct_fuzzing))]
    fn into_result(self) -> Result<Cow<'a, [u8]>, Error> {
        self
    }
}

/// A whole answer `R`: the input itself when nothing in it changes, or a new vector.
pub(crate) struct Whole<'a, R> {
    /// The input.
    src: &'a [u8],
    /// The answer.
    answer: PhantomData<R>,
}

impl<'a, R> Whole<'a, R> {
    /// The whole answer for `src`.
    #[inline]
    pub(crate) const fn new(src: &'a [u8]) -> Whole<'a, R> {
        Whole { src, answer: PhantomData }
    }
}

#[expect(clippy::inline_always, reason = "the answer is built inside the function compiled with the vector feature")]
impl<'a, R: Decoded<'a>> Finish for Whole<'a, R> {
    type Answer = R;

    #[inline(always)]
    fn src(&self) -> &[u8] {
        self.src
    }

    #[inline(always)]
    fn unchanged(self) -> R {
        R::unchanged(self.src)
    }

    #[inline(always)]
    fn fault(self, at: usize) -> R {
        R::fault(at)
    }

    #[inline(always)]
    fn output<const ROOM: usize>(self, out: &[u8; ROOM], len: usize) -> R {
        R::octets(new_vector(out, len))
    }

    #[expect(unsafe_code, reason = "a vector takes the length that the decoder gives")]
    #[inline(always)]
    unsafe fn in_place<D: InPlace>(self, first: usize, decoder: D) -> R {
        let (head, rest) = split_first(self.src, first);
        // No output is longer than its input, so the vector has room for any, and for the stores of a last step past
        // it.
        let mut octets = Vec::with_capacity(self.src.len() + 32);
        octets.extend_from_slice(head);
        match decoder.decode(rest, &mut Room::spare(&mut octets)) {
            Ok(Ok(len)) => {
                debug_assert!(len <= octets.capacity() - octets.len(), "a room of fewer than {len} bytes was filled");
                // SAFETY: the caller says that the decoder wrote the first `len` bytes of the room, which is the spare
                // capacity.
                unsafe {
                    octets.set_len(octets.len() + len);
                }
                R::octets(octets)
            }
            Ok(Err(at)) => R::fault(head.len() + at),
            // Cannot happen, as said above.
            Err(NoRoom) => R::unchanged(self.src),
        }
    }
}
