//! The shuffles that spell and compact bytes, one for every mask of the lanes they are for, and the lengths they give.
//!
//! A shuffle that spells has its length in the bytes that no output uses, so that one address gives both. The length is
//! loaded from there and not taken from the vector: that move takes longer than a load and holds up where the next
//! output goes.

/// A table at the alignment of a line of the cache, so that every entry lies within one, and SSE code can shuffle by an
/// entry in memory.
#[repr(align(64))]
pub(super) struct Aligned<T>(pub(super) T);

/// How lanes are moved together, for every mask of eight to drop. The tables lie side by side, so that one address
/// leads to all.
#[repr(C, align(64))]
struct Compactions {
    /// The indices of the lanes that stay, in order from lane 0 on, and `0x80`, which picks zero, after them; and the
    /// same from lane 8 on.
    orders: [[[u8; 8]; 256]; 2],
    /// How many lanes stay.
    kept: [u8; 256],
}

/// The one [`Compactions`].
static COMPACTIONS: Compactions = Compactions {
    orders: [compactions(0), compactions(8)],
    kept: kept(),
};

/// The number of lanes that every mask of eight to drop leaves.
const fn kept() -> [u8; 256] {
    let mut table = [8; 256];
    let mut rest = table.as_mut_slice();
    let mut dropped = 0u8;
    while let [count, tail @ ..] = rest {
        let mut lane = 0;
        while lane < 8 {
            *count -= dropped >> lane & 1;
            lane += 1;
        }
        dropped = dropped.wrapping_add(1);
        rest = tail;
    }
    table
}

/// How many of the eight lanes of a half `dropped` leaves.
#[inline]
pub(super) fn kept_of(dropped: u8) -> usize {
    #[expect(clippy::indexing_slicing, reason = "a byte indexes one of the 256 entries")]
    let kept = COMPACTIONS.kept[usize::from(dropped)];
    usize::from(kept)
}

/// The output of eight bytes as indices, at most 24, and its length in the eight bytes after them.
pub(super) type Eight = [[u8; 16]; 2];

/// The length in an entry of [`EIGHTS`].
#[inline]
pub(super) const fn eight_len([_, back]: &Eight) -> usize {
    let [.., b0, b1, b2, b3, b4, b5, b6, b7] = *back;
    #[cfg(target_pointer_width = "64")]
    let len = usize::from_le_bytes([b0, b1, b2, b3, b4, b5, b6, b7]);
    #[cfg(target_pointer_width = "32")]
    let len = {
        let _ = (b4, b5, b6, b7);
        usize::from_le_bytes([b0, b1, b2, b3])
    };
    len
}

/// The output of eight bytes, for every mask of those that stay, as indices into 32 bytes: the eight bytes as they are
/// copied (0 to 7), their high hex digits (8 to 15), their low hex digits (16 to 23) and `%` (24 to 31).
#[cfg(target_arch = "aarch64")]
pub(super) const EIGHTS: &Aligned<[Eight; 256]> = &Aligned(eights(24, 16));

/// The output of eight bytes, for every mask of those that stay, as indices into sixteen bytes: each byte as it is
/// copied or, where it is escaped, its low hex digit (0 to 7), and their high hex digits (8 to 15). `%` is `0xFF`,
/// which picks zero.
#[cfg(not(target_arch = "aarch64"))]
pub(super) const EIGHTS: &Aligned<[Eight; 256]> = &Aligned(eights(0xFF, 0));

/// The table [`EIGHTS`] with the index `percent` for `%`, and `low` for the first low digit.
const fn eights(percent: u8, low: u8) -> [Eight; 256] {
    let mut table = [[[0; 16]; 2]; 256];
    let mut rest = table.as_mut_slice();
    let mut kept = 0u8;
    while let [entry, tail @ ..] = rest {
        let (mut words, mut len, mut lane) = ([0u128; 2], 0, 0);
        while lane < 8 {
            if kept >> lane & 1 == 0 {
                push(&mut words, &mut len, percent);
                push(&mut words, &mut len, 8 + lane);
                push(&mut words, &mut len, low + lane);
            } else {
                push(&mut words, &mut len, lane);
            }
            lane += 1;
        }
        let [front, back] = words;
        *entry = [front.to_le_bytes(), (back | (len as u128) << 64).to_le_bytes()];
        kept = kept.wrapping_add(1);
        rest = tail;
    }
    table
}

/// Appends `byte` to the `len` bytes in `words`, the first in the lowest bits.
const fn push(words: &mut [u128; 2], len: &mut u32, byte: u8) {
    let [front, back] = words;
    let word = if *len < 16 { front } else { back };
    *word |= (byte as u128) << (8 * (*len % 16));
    *len += 1;
}

/// The length in an entry of [`FOURS`], or up to the end of a half of an entry of [`PAIRS_OF_FOURS`].
#[cfg(not(target_arch = "aarch64"))]
#[inline]
pub(super) fn four_len([.., low, high, _, _]: &[u8; 16]) -> usize {
    usize::from(u16::from_le_bytes([*low, *high]))
}

/// The output of four bytes, for every mask of those that stay, as indices into sixteen bytes: the four bytes as they
/// are copied (0 to 3), their high hex digits (4 to 7), their low hex digits (8 to 11) and `%` (12). The length is in
/// the bytes after the twelve that an output has at most.
#[cfg(not(target_arch = "aarch64"))]
pub(super) const FOURS: &Aligned<[[u8; 16]; 16]> = &Aligned({
    let mut table = [[0; 16]; 16];
    let mut rest = table.as_mut_slice();
    let mut kept = 0;
    while let [entry, tail @ ..] = rest {
        *entry = four(kept, 0).to_le_bytes();
        kept += 1;
        rest = tail;
    }
    table
});

/// The output of eight bytes, for every mask of those that stay, as two entries of [`FOURS`], the one for the first
/// four bytes first. The length in the second is that of both.
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub(super) const PAIRS_OF_FOURS: &Aligned<[[[u8; 16]; 2]; 256]> = &Aligned({
    let mut table = [[[0; 16]; 2]; 256];
    let mut rest = table.as_mut_slice();
    let mut kept = 0u8;
    while let [entry, tail @ ..] = rest {
        let first = four(kept & 0x0F, 0);
        *entry = [first.to_le_bytes(), four(kept >> 4, first >> 96).to_le_bytes()];
        kept = kept.wrapping_add(1);
        rest = tail;
    }
    table
});

/// The entry of [`FOURS`] for `kept`, with `before` added to its length.
#[cfg(not(target_arch = "aarch64"))]
const fn four(kept: u8, before: u128) -> u128 {
    let (mut words, mut len, mut lane) = ([0u128; 2], 0, 0);
    while lane < 4 {
        if kept >> lane & 1 == 0 {
            push(&mut words, &mut len, 12);
            push(&mut words, &mut len, 4 + lane);
            push(&mut words, &mut len, 8 + lane);
        } else {
            push(&mut words, &mut len, lane);
        }
        lane += 1;
    }
    let [word, _] = words;
    word | (len as u128 + before) << 96
}

/// The entries of [`COMPACTIONS`] for the two halves of sixteen lanes, of which `dropped` has the masks, as words in
/// memory order.
#[inline]
pub(super) fn compaction_of([first, last]: [u8; 2]) -> [u64; 2] {
    let [from_0, from_8] = &COMPACTIONS.orders;
    #[expect(clippy::indexing_slicing, reason = "a byte indexes one of the 256 entries")]
    let (front, back) = (&from_0[usize::from(first)], &from_8[usize::from(last)]);
    [u64::from_le_bytes(*front), u64::from_le_bytes(*back)]
}

/// The table of [`Compactions::orders`] for the lanes from `base` on.
const fn compactions(base: u64) -> [[u8; 8]; 256] {
    let mut table = [[0; 8]; 256];
    let mut rest = table.as_mut_slice();
    let mut dropped = 0u8;
    while let [entry, tail @ ..] = rest {
        let (mut indices, mut len, mut lane) = (0x8080_8080_8080_8080u64, 0, 0);
        while lane < 8 {
            if dropped >> lane & 1 == 0 {
                indices = indices & !(0xFF << (8 * len)) | (base + lane) << (8 * len);
                len += 1;
            }
            lane += 1;
        }
        *entry = indices.to_le_bytes();
        dropped = dropped.wrapping_add(1);
        rest = tail;
    }
    table
}

#[cfg(test)]
mod tests {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    use crate::scan::simd::tables::PAIRS_OF_FOURS;
    use crate::scan::simd::tables::{COMPACTIONS, EIGHTS, eight_len, kept_of};
    #[cfg(not(target_arch = "aarch64"))]
    use crate::scan::simd::tables::{FOURS, four_len};
    use std::vec::Vec;

    /// What `lanes` lanes spell, of which `kept` marks those that stay: `b` for a byte, or `%` and `h` and `l` for its
    /// high and its low digit, each with its lane.
    fn spelled(kept: usize, lanes: u8) -> Vec<(char, u8)> {
        (0..lanes)
            .flat_map(|lane| {
                if kept >> lane & 1 == 0 {
                    std::vec![('%', 0), ('h', lane), ('l', lane)]
                } else {
                    std::vec![('b', lane)]
                }
            })
            .collect()
    }

    #[test]
    fn eight_bytes_are_spelled_by_their_entry() {
        for (kept, entry) in EIGHTS.0.iter().enumerate() {
            let picked = |index: &u8| match *index {
                #[cfg(target_arch = "aarch64")]
                index @ 16..24 => ('l', index - 16),
                #[cfg(target_arch = "aarch64")]
                24 => ('%', 0),
                0xFF => ('%', 0),
                index @ 8..16 => ('h', index - 8),
                // The low digit of an escaped byte lies where the byte would.
                index if cfg!(not(target_arch = "aarch64")) && kept >> index & 1 == 0 => ('l', index),
                index => ('b', index),
            };
            let output: Vec<_> = entry.as_flattened().iter().take(eight_len(entry)).map(picked).collect();
            assert_eq!(output, spelled(kept, 8), "{kept:#b}");
        }
    }

    #[cfg(not(target_arch = "aarch64"))]
    #[test]
    fn four_bytes_are_spelled_by_their_entry() {
        let picked = |index: &u8| match *index {
            12 => ('%', 0),
            index @ 8..12 => ('l', index - 8),
            index @ 4..8 => ('h', index - 4),
            index => ('b', index),
        };
        for (kept, entry) in FOURS.0.iter().enumerate() {
            let output: Vec<_> = entry.iter().take(four_len(entry)).map(picked).collect();
            assert_eq!(output, spelled(kept, 4), "{kept:#b}");
        }
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        for (kept, [first, second]) in PAIRS_OF_FOURS.0.iter().enumerate() {
            let len = four_len(first);
            let output: Vec<_> = first.iter().take(len).map(picked).collect();
            assert_eq!(output, spelled(kept & 0x0F, 4), "{kept:#b}");
            let output: Vec<_> = second.iter().take(four_len(second) - len).map(picked).collect();
            assert_eq!(output, spelled(kept >> 4, 4), "{kept:#b}");
        }
    }

    #[test]
    fn a_compaction_keeps_every_lane_that_is_not_dropped_in_order() {
        for (table, base) in COMPACTIONS.orders.iter().zip([0, 8]) {
            for (dropped, entry) in table.iter().enumerate() {
                let kept: Vec<u8> = (0..8).filter(|lane| dropped >> lane & 1 == 0).map(|lane| base + lane).collect();
                assert_eq!(entry.get(..kept.len()), Some(&kept[..]), "{dropped:#b}");
                assert!(entry.iter().skip(kept.len()).all(|&index| index == 0x80), "{dropped:#b}");
                assert_eq!(kept_of(u8::try_from(dropped).unwrap()), kept.len());
                assert_eq!(eight_len(&EIGHTS.0[!dropped & 0xFF]), 8 + 2 * (8 - kept.len()));
            }
        }
    }
}
