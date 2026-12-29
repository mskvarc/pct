//! How the kernels load input shorter than the vectors it fills: by loads that overlap, so that no length costs a loop and
//! no byte past the end is read, and by shuffles that put what was loaded in order.
#![expect(clippy::inline_always, reason = "the kernels must inline into the functions compiled with each vector feature")]

use crate::scan::simd::vector::{Expand, Words};

/// Input of eight to sixteen bytes as one vector of two words that overlap: the first eight bytes in lanes 0 to 7 and the
/// last eight in lanes 8 to 15. `None` for fewer bytes.
#[inline(always)]
pub(super) fn two_eights<V: Words>(token: V, bytes: &[u8]) -> Option<V> {
    let (first, last) = (bytes.first_chunk::<8>()?, bytes.last_chunk::<8>()?);
    Some(token.words(u64::from_le_bytes(*first), u64::from_le_bytes(*last)))
}

/// Input of four to eight bytes as one vector of two words that overlap: the first four bytes in lanes 0 to 3 and the
/// last four in lanes 4 to 7, and the same again in lanes 8 to 15. `None` for fewer bytes.
#[inline(always)]
pub(super) fn two_fours<V: Words>(token: V, bytes: &[u8]) -> Option<V> {
    let (first, last) = (bytes.first_chunk::<4>()?, bytes.last_chunk::<4>()?);
    let word = u64::from(u32::from_le_bytes(*first)) | u64::from(u32::from_le_bytes(*last)) << 32;
    Some(token.words(word, word))
}

/// Input of four to eight bytes in order in one word, with zeros past its end: the last four moved to where the first
/// four end. `None` for any other length.
#[inline(always)]
pub(super) fn one_word(src: &[u8]) -> Option<u64> {
    match (src.len(), src.first_chunk::<4>(), src.last_chunk::<4>()) {
        (4..=8, Some(first), Some(last)) => Some(u64::from(u32::from_le_bytes(*first)) | u64::from(u32::from_le_bytes(*last)) << (8 * (src.len() - 4))),
        _ => None,
    }
}

/// Input of four to fifteen bytes as one vector of four words of four bytes, in which every byte of it is: from eight
/// bytes on the vector of [`two_eights`], and for fewer the first four bytes twice and then the last four twice. `None`
/// for other lengths.
///
/// It is for a CPU on which a branch that is predicted wrong costs more than two more loads. The lengths of short texts
/// that follow one another, such as the parts of a URL, lie below eight and above it with no pattern, and here no branch
/// depends on that.
#[inline(always)]
pub(super) fn four_fours<V: Words>(token: V, bytes: &[u8]) -> Option<V> {
    let len = bytes.len();
    let (4..16, Some(first), Some(last)) = (len, bytes.first_chunk::<4>(), bytes.last_chunk::<4>()) else {
        return None;
    };
    // Four from eight bytes on, and zero below. The compiler does not see that the two words lie in bounds.
    let second = len >> 1 & 4;
    #[expect(unsafe_code, reason = "a load without a check, which would be a branch")]
    // SAFETY: there are at least four bytes, and at least eight where `second` is four.
    let after_first = unsafe { word_at(bytes, second) };
    #[expect(unsafe_code, reason = "as above")]
    // SAFETY: as above, counted from the end.
    let before_last = unsafe { word_at(bytes, len - 4 - second) };
    Some(token.fours([u32::from_le_bytes(*first), after_first, before_last, u32::from_le_bytes(*last)]))
}

/// The four bytes of `bytes` from `at` on, the first one lowest.
///
/// # Safety
///
/// `at + 4` is at most the length of `bytes`.
#[expect(unsafe_code, reason = "a load without a check")]
#[inline(always)]
unsafe fn word_at(bytes: &[u8], at: usize) -> u32 {
    debug_assert!(at + 4 <= bytes.len(), "four bytes at {at} of {}", bytes.len());
    // SAFETY: the caller says that the four bytes lie in `bytes`, and an array of bytes has no alignment.
    u32::from_le_bytes(unsafe { bytes.as_ptr().add(at).cast::<[u8; 4]>().read() })
}

/// Input of four to fifteen bytes as the vector of [`two_eights`] or of [`two_fours`], and the bytes in a word of it.
/// `None` for fewer than four bytes.
#[inline(always)]
pub(super) fn two_words<V: Words>(token: V, bytes: &[u8]) -> Option<(V, usize)> {
    if let Some(vector) = two_eights(token, bytes) {
        Some((vector, 8))
    } else {
        two_fours(token, bytes).map(|vector| (vector, 4))
    }
}

/// Indices that move the lanes of a vector down: the sixteen from `k` on pick lanes `k` to 15 into lanes 0 to `15 - k`
/// and zero after them, so that `16 - t` moves the last `t` lanes to the front. `0x80` picks zero on every instruction
/// set, since bit 7 clears a `pshufb` lane and 128 is past every table.
pub(super) const SLIDE: &[u8; 48] = &{
    let mut slide = [0x80; 48];
    let mut rest = slide.as_mut_slice();
    let mut lane = 0;
    while let [index, tail @ ..] = rest
        && lane < 16
    {
        *index = lane;
        lane += 1;
        rest = tail;
    }
    slide
};

/// For input of `len` bytes, 4 to 15, the indices that put its bytes in order from the vector of [`two_words`]:
/// eight to fifteen bytes are the first eight in lanes 0 to 7 and the last eight in lanes 8 to 15, four to seven the
/// first four in lanes 0 to 3 and the last four in lanes 4 to 7. Entry `len - 4`; lanes past the input pick zero.
const GATHER: &[[u8; 16]; 12] = &{
    let mut table = [[0x80; 16]; 12];
    let mut rest = table.as_mut_slice();
    let mut len = 4u8;
    while let [entry, tail @ ..] = rest {
        // The lanes from `back` on hold the bytes from `len - back` on, `shift` lanes further up.
        let (back, shift) = if len >= 8 { (8, 16 - len) } else { (4, 8 - len) };
        let mut lanes = entry.as_mut_slice();
        let mut lane = 0u8;
        while let [index, after @ ..] = lanes {
            if lane < back {
                *index = lane;
            } else if lane < len {
                *index = lane + shift;
            }
            lane += 1;
            lanes = after;
        }
        len += 1;
        rest = tail;
    }
    table
};

/// The bytes of `src`, four to fifteen of them, in order from lane 0 and zeros after them, or `None` for other lengths.
#[inline(always)]
pub(super) fn gather<V: Expand>(token: V, src: &[u8]) -> Option<V> {
    let (words, _) = two_words(token, src)?;
    let gather = src.len().checked_sub(4).and_then(|entry| GATHER.get(entry))?;
    Some(words.pick(token.load(gather)))
}

/// `v` with its lanes moved `by` lanes down, zeros coming in at the top, for `by` up to 32.
#[inline(always)]
pub(super) fn slid<V: Expand>(token: V, v: V, by: usize) -> V {
    match SLIDE.get(by..).and_then(<[u8]>::first_chunk::<16>) {
        Some(slide) => v.pick(token.load(slide)),
        None => token.splat(0),
    }
}

/// The vectors of `src`, more than `16 * (N - 1)` bytes and at most `16 * N`, in order with zeros past the end, or
/// `None` for fewer than four bytes. The last vector comes from the last sixteen bytes, so nothing past the end is read.
#[inline(always)]
pub(super) fn vectors<V: Expand, const N: usize>(token: V, src: &[u8]) -> Option<[V; N]> {
    let last = match src.last_chunk::<16>() {
        Some(last) if N == 1 => token.load(last),
        Some(last) => slid(token, token.load(last), 16 * N - src.len()),
        None => gather(token, src)?,
    };
    let mut vectors = [last; N];
    let (chunks, _) = src.as_chunks::<16>();
    for (vector, chunk) in vectors.iter_mut().take(N - 1).zip(chunks) {
        *vector = token.load(chunk);
    }
    Some(vectors)
}
