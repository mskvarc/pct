//! Where a class stops: the class scans, the masks of the bytes to escape, and the stop counts.
#![expect(clippy::inline_always, reason = "the kernels must inline into the functions compiled with each vector feature")]

use crate::scan::{
    AsciiBits,
    HighBytes,
    ScanClass,
    scalar,
    simd::{
        load::two_words,
        vector::{Lookup, Vector, Words},
    },
};

/// The position of the first set bit among `masks`, the masks of consecutive vectors from `base`.
#[inline(always)]
fn first_set<V: Vector>(masks: [u64; 4], base: usize) -> Option<usize> {
    masks
        .iter()
        .enumerate()
        .find(|(_, mask)| **mask != 0)
        .map(|(n, mask)| base + n * V::LANES + mask.trailing_zeros() as usize)
}

/// The lanes of `v` that a class passes: those its tables `lo` and `hi` keep, and every non-ASCII byte when `high`
/// passes them.
///
/// A function rather than a closure, since a closure is not always inlined into the function compiled with the vector
/// feature, and every intrinsic in it then stays a call.
#[inline(always)]
pub(super) fn kept<V: Lookup>(v: V, lo: V, hi: V, high: HighBytes) -> V {
    match high {
        HighBytes::Stop => v.keep(lo, hi),
        HighBytes::Pass => v.keep(lo, hi).or(v.high()),
    }
}

/// The mask of the lanes of a vector of kept lanes, `kept`, that stop a scan.
#[inline(always)]
pub(super) fn stop_mask<V: Vector>(kept: V) -> u64 {
    !kept.mask() & V::FULL
}

/// The position of the first byte of `hay` that `class` does not pass, or the length of `hay`.
#[inline(always)]
pub(crate) fn find_stop<V: Lookup>(token: V, hay: &[u8], class: &ScanClass) -> usize {
    let (lo, hi) = token.tables(class.ascii());
    let high = class.high();
    let (chunks, _) = V::split(hay);
    let (quads, singles) = chunks.as_chunks::<4>();
    for (q, [qa, qb, qc, qd]) in quads.iter().enumerate() {
        let a = kept(token.load(qa), lo, hi, high);
        let b = kept(token.load(qb), lo, hi, high);
        let c = kept(token.load(qc), lo, hi, high);
        let d = kept(token.load(qd), lo, hi, high);
        if !a.and(b).and(c.and(d)).all()
            && let Some(at) = first_set::<V>([stop_mask(a), stop_mask(b), stop_mask(c), stop_mask(d)], q * 4 * V::LANES)
        {
            return at;
        }
    }
    let mut done = quads.len() * 4 * V::LANES;
    for chunk in singles {
        let mask = stop_mask(kept(token.load(chunk), lo, hi, high));
        if mask != 0 {
            return done + mask.trailing_zeros() as usize;
        }
        done += V::LANES;
    }
    match V::last(hay) {
        _ if done == hay.len() => done,
        Some(last) => {
            // The last vector overlaps bytes already scanned, whose lanes are shifted out.
            let mask = stop_mask(kept(token.load(last), lo, hi, high)) >> (done + V::LANES - hay.len());
            if mask == 0 { hay.len() } else { done + mask.trailing_zeros() as usize }
        }
        // Input shorter than one vector.
        None => done + scalar::find_stop_words(hay.get(done..).unwrap_or_default(), class),
    }
}

/// The position of the first byte of `hay`, shorter than [`SHORT`](crate::scan::SHORT) bytes, that `class` does not
/// pass, or the length of `hay`, from one or two vectors.
///
/// Sixteen to 31 bytes are the first and the last sixteen, in two vectors, and four to fifteen the vector of
/// [`two_words`], whose lanes from `half` on hold the bytes that end the input, so that a stop there lies
/// `len - 2 * half` places after its lane. The class comes as the two words of its ASCII bitmap and its treatment of
/// non-ASCII bytes, by value, so that a caller across a call keeps it in registers. Fewer than four bytes are tested
/// one at a time here, as every short kernel takes them, so that the caller's dispatch is the call alone.
#[inline(always)]
pub(crate) fn find_stop_short<V: Lookup + Words>(token: V, hay: &[u8], ascii: AsciiBits, high: HighBytes) -> usize {
    let len = hay.len();
    if let (Some(first), Some(last)) = (hay.first_chunk::<16>(), hay.last_chunk::<16>()) {
        // Sixteen to 31 bytes: the first and the last sixteen, overlapping.
        let (lo, hi) = token.tables(ascii);
        let (front, back) = (kept(token.load(first), lo, hi, high), kept(token.load(last), lo, hi, high));
        if front.and(back).all() {
            return len;
        }
        let (front, back) = (stop_mask(front), stop_mask(back));
        return if front != 0 {
            front.trailing_zeros() as usize
        } else {
            len - 16 + back.trailing_zeros() as usize
        };
    }
    let Some((vector, half)) = two_words(token, hay) else {
        return scalar::find_stop(hay, &ScanClass::from_ascii(ascii, high));
    };
    let (lo, hi) = token.tables(ascii);
    let kept = kept(vector, lo, hi, high);
    // Every lane holds a byte of the input, so a test of all lanes answers for the input that needs no escape.
    if kept.all() {
        return len;
    }
    let mask = stop_mask(kept) & ((1 << (2 * half)) - 1);
    match mask.trailing_zeros() as usize {
        _ if mask == 0 => len,
        lane if lane < half => lane,
        lane => lane + len - 2 * half,
    }
}

/// The bytes of `hay`, shorter than [`SHORT`](crate::scan::SHORT) bytes, that the class does not pass, as one bit each
/// from bit 0 on: the scan of [`find_stop_short`] for a caller that goes on to escape those bytes, and so tests no byte
/// twice.
///
/// The lanes are those of that scan. That every one passes is asked first and answered as fast, and only a mask with a
/// bit set is moved to where its bytes were read from.
#[inline(always)]
pub(crate) fn stops_short<V: Lookup + Words>(token: V, hay: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    let len = hay.len();
    let (lo, hi) = token.tables(ascii);
    if let (Some(first), Some(last)) = (hay.first_chunk::<16>(), hay.last_chunk::<16>()) {
        let (front, back) = (kept(token.load(first), lo, hi, high), kept(token.load(last), lo, hi, high));
        if front.and(back).all() {
            return 0;
        }
        return stop_mask(front) | stop_mask(back) << (len - 16);
    }
    let Some((vector, half)) = two_words(token, hay) else {
        return stops_of_fewest(hay, &ScanClass::from_ascii(ascii, high));
    };
    let kept = kept(vector, lo, hi, high);
    if kept.all() {
        return 0;
    }
    let mask = stop_mask(kept);
    let part = (1 << half) - 1;
    mask & part | (mask >> half & part) << (len - half)
}

/// [`stops_short`] of fewer than four bytes, which fill no vector. The scan that stops at the first of them answers for
/// input without any, by far the most, before a mask is worth its steps.
fn stops_of_fewest(hay: &[u8], class: &ScanClass) -> u64 {
    if scalar::find_stop(hay, class) == hay.len() {
        return 0;
    }
    hay.iter().enumerate().fold(0, |mask, (at, &byte)| mask | u64::from(!class.passes(byte)) << at)
}

/// [`stops_short`] for input of 32 to 63 bytes: the vectors from its start and those that end with it, which overlap.
#[inline(always)]
pub(crate) fn stops_medium<V: Lookup>(token: V, hay: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    let (lo, hi) = token.tables(ascii);
    let (chunks, _) = V::split(hay);
    let last = V::last(hay).map_or(token, |last| token.load(last));
    let past = hay.len().saturating_sub(V::LANES);
    let last = kept(last, lo, hi, high);
    let mut vectors = [last; 4];
    let mut all = last;
    for (vector, chunk) in vectors.iter_mut().zip(chunks) {
        *vector = kept(token.load(chunk), lo, hi, high);
        all = all.and(*vector);
    }
    if all.all() {
        return 0;
    }
    let mut mask = stop_mask(last) << past;
    for (n, (vector, _)) in vectors.iter().zip(chunks).enumerate() {
        mask |= stop_mask(*vector) << (n * V::LANES);
    }
    mask
}

/// The number of bytes of `hay`, shorter than [`SHORT`](crate::scan::SHORT) bytes, that the class does not pass,
/// from one or two vectors.
///
/// The vectors are the overlapping loads of [`find_stop_short`], and a lane that holds a byte another lane already
/// holds is left out of the count: the first lanes of the last sixteen bytes, and the first lanes of the back half of
/// the words. The class comes by value as it does there. Fewer than four bytes are counted one at a time here, as
/// there.
#[inline(always)]
pub(crate) fn count_stops_short<V: Lookup + Words>(token: V, hay: &[u8], ascii: AsciiBits, high: HighBytes) -> usize {
    let len = hay.len();
    if let (Some(first), Some(last)) = (hay.first_chunk::<16>(), hay.last_chunk::<16>()) {
        // Sixteen to 31 bytes: the first sixteen, and the last sixteen without the `32 - len` they share.
        let (lo, hi) = token.tables(ascii);
        let (front, back) = (
            stop_mask(kept(token.load(first), lo, hi, high)),
            stop_mask(kept(token.load(last), lo, hi, high)),
        );
        return (front.count_ones() + (back >> (32 - len)).count_ones()) as usize;
    }
    // Lanes 0 to `half` hold the first bytes and lanes `half` to `2 * half` the last ones, of which the first
    // `2 * half - len` are the same bytes again.
    let Some((vector, half)) = two_words(token, hay) else {
        return scalar::count_stops(hay, &ScanClass::from_ascii(ascii, high));
    };
    let (lo, hi) = token.tables(ascii);
    let counted = ((1 << half) - 1) | ((1 << (2 * half)) - (1 << (3 * half - len)));
    (stop_mask(kept(vector, lo, hi, high)) & counted).count_ones() as usize
}

/// The number of bytes of `hay` that `class` does not pass: whole chunks, then the last whole chunk again for the bytes
/// after them, without the lanes the chunks before already counted.
#[inline(always)]
pub(crate) fn count_stops<V: Lookup>(token: V, hay: &[u8], class: &ScanClass) -> usize {
    let tables = token.tables(class.ascii());
    let high = class.high();
    let (chunks, tail) = V::split(hay);
    // Adding up the lanes of a vector of 32 takes as many steps as the masks of a few of them.
    let count = if V::LANES == 32 && chunks.len() < 6 {
        let mut count = 0;
        for chunk in chunks {
            count += stop_mask(kept_of(token, chunk, tables, high)).count_ones() as usize;
        }
        count
    } else {
        V::LANES * chunks.len() - count_kept(token, chunks, tables, high)
    };
    match V::last(hay) {
        Some(last) if !tail.is_empty() => count + (stop_mask(kept_of(token, last, tables, high)) >> (V::LANES - tail.len())).count_ones() as usize,
        Some(_) | None => count + scalar::count_stops(tail, class),
    }
}

/// `0xFF` in the lanes of `chunk` that the class of `tables` and `high` passes, and zero in the others.
#[inline(always)]
fn kept_of<V: Lookup>(token: V, chunk: &V::Chunk, (lo, hi): (V, V), high: HighBytes) -> V {
    kept(token.load(chunk), lo, hi, high)
}

/// The number of bytes of `chunks` that the class of `tables` and `high` passes.
///
/// They are counted lane by lane, since `0xFF` is one less than nothing, and the lanes are added up before one of them
/// can overflow. That takes one step for each chunk, where a mask and its ones take two or three.
#[inline(always)]
fn count_kept<V: Lookup>(token: V, chunks: &[V::Chunk], tables: (V, V), high: HighBytes) -> usize {
    let mut count = 0;
    for chunks in chunks.chunks(4 * 63) {
        let (fours, rest) = chunks.as_chunks::<4>();
        // Two counts, so that one subtraction need not wait for the one before.
        let (mut even, mut odd) = (token.splat(0), token.splat(0));
        for [first, second, third, fourth] in fours {
            even = even.less(kept_of(token, first, tables, high)).less(kept_of(token, third, tables, high));
            odd = odd.less(kept_of(token, second, tables, high)).less(kept_of(token, fourth, tables, high));
        }
        for chunk in rest {
            even = even.less(kept_of(token, chunk, tables, high));
        }
        count += even.total() + odd.total();
    }
    count
}
