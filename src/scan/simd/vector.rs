//! The operations the kernels need from a vector of bytes, so that each algorithm is written once for every
//! instruction set.
#![expect(
    clippy::inline_always,
    reason = "vector methods must inline into the functions compiled with each vector feature"
)]

use crate::scan::AsciiBits;

/// A vector of bytes whose comparisons give `0x00` or `0xFF` lanes.
///
/// A value exists only on a CPU that runs the type's instructions: it is made in a function compiled with the feature,
/// after the feature was detected or because the target always has it. The value is the proof each method relies on,
/// so the kernels taking one are safe code.
pub(crate) trait Vector: Copy {
    /// Bytes per vector.
    const LANES: usize;
    /// A mask with one bit per lane.
    const FULL: u64;
    /// The bytes one load reads.
    type Chunk;

    /// `bytes` as whole chunks, and the bytes after them.
    fn split(bytes: &[u8]) -> (&[Self::Chunk], &[u8]);
    /// The last whole chunk of `bytes`, if `bytes` holds one.
    fn last(bytes: &[u8]) -> Option<&Self::Chunk>;
    /// The vector of `chunk`.
    fn load(self, chunk: &Self::Chunk) -> Self;
    /// `byte` in every lane.
    fn splat(self, byte: u8) -> Self;
    /// `0xFF` where the lanes are equal.
    fn eq(self, other: Self) -> Self;
    /// Lane-wise OR.
    fn or(self, other: Self) -> Self;
    /// Lane-wise AND.
    fn and(self, other: Self) -> Self;
    /// `0xFF` where the lane is an ASCII hex digit.
    fn hex(self) -> Self;
    /// Bit `i` set where lane `i` is `0xFF`.
    fn mask(self) -> u64;
    /// Whether every lane is `0xFF`, cheaper than the mask where the mask takes several steps.
    #[inline(always)]
    fn all(self) -> bool {
        self.mask() == Self::FULL
    }
    /// Whether some lane is `0xFF`, where every lane is `0xFF` or `0x00`.
    #[inline(always)]
    fn any(self) -> bool {
        self.mask() != 0
    }
    /// The masks of up to 64 lanes of consecutive vectors, the first in the low bits: one mask of all of them costs
    /// less than one each where a mask takes several steps.
    #[inline(always)]
    fn masks<const N: usize>(lanes: [Self; N]) -> u64 {
        lanes.iter().enumerate().fold(0, |mask, (n, lanes)| mask | lanes.mask() << (n * Self::LANES))
    }
}

/// A vector with a sixteen-entry table lookup, for the class test of any set.
///
/// For a set of ASCII bytes, `kept(b) = BITMAP[b >> 3] & BIT[b & 7] != 0`, where `BITMAP` is the set's 128-bit bitmap
/// as sixteen bytes in memory order and `BIT[i] = 1 << i`: two lookups of sixteen entries and a test. A non-ASCII byte
/// is never kept, each instruction set for its own reason: `tbl` and `swizzle` give 0 for the index `b >> 3` of 16 or
/// more, and `pshufb`, which reads only bit 7 and the low nibble of an index, gives 0 for the `BIT` lookup indexed by
/// the byte itself, whose bit 7 is set. The table is the bitmap itself, so a class needs nothing derived.
pub(crate) trait Lookup: Vector {
    /// The `BITMAP` of a class that passes the ASCII bytes `ascii`, and the fixed `BIT` table, in every 128-bit
    /// lane.
    fn tables(self, ascii: AsciiBits) -> (Self, Self);
    /// `0xFF` where the lane is an ASCII byte of the class whose tables are `bitmap` and `bit`.
    fn keep(self, bitmap: Self, bit: Self) -> Self;
    /// `0xFF` where the lane is `0x80` or above.
    fn high(self) -> Self;
}

/// `BIT[i] = 1 << (i & 7)`, twice, so that a lookup by the low nibble gives the bit of the low three bits.
pub(crate) const BIT: [u8; 16] = [1, 2, 4, 8, 16, 32, 64, 128, 1, 2, 4, 8, 16, 32, 64, 128];

/// The number of lanes that every mask of eight marks.
pub(super) const ONES: &[u8; 256] = &{
    let mut table = [0; 256];
    let mut rest = table.as_mut_slice();
    let mut mask = 0u8;
    while let [count, tail @ ..] = rest {
        let mut bits = mask;
        while bits != 0 {
            *count += bits & 1;
            bits >>= 1;
        }
        mask = mask.wrapping_add(1);
        rest = tail;
    }
    table
};

/// A sixteen-lane vector that can be built from two words, so that input shorter than a vector is read as two words
/// that overlap, with no byte read past its end. Every instruction set the kernels use has it, SSE2 alone included.
pub(crate) trait Words: Vector<Chunk = [u8; 16]> {
    /// The bytes of `low` in lanes 0 to 7 and those of `high` in lanes 8 to 15, in memory order.
    fn words(self, low: u64, high: u64) -> Self;
}

/// A sixteen-lane vector with the operations of escaping and decoding: the hex digits of each lane, shuffles within one
/// vector and across two, and the stores.
pub(crate) trait Expand: Lookup<Chunk = [u8; 16]> + Words {
    /// Lane-wise XOR.
    fn xor(self, other: Self) -> Self;
    /// `table[lane >> 4]` and `table[lane & 0x0F]` in every lane: the hex digits of each byte when `table` holds the
    /// sixteen digits.
    fn digits(self, table: Self) -> (Self, Self);
    /// The low halves of `self` and `other` side by side, and their high halves side by side.
    fn halves(self, other: Self) -> (Self, Self);
    /// Lane `i` of the result is byte `index[i]` of the 32 bytes of `low` followed by `high`; every index is below 32.
    fn shuffle(low: Self, high: Self, index: Self) -> Self;
    /// Lane `i` of the result is lane `index[i]` of `self` for an index below 16, and zero for an index of `0x80` or
    /// more; no other index is given.
    fn pick(self, index: Self) -> Self;
    /// Writes the sixteen lanes to `out`.
    fn store(self, out: &mut [u8; 16]);
    /// Lanes 8 to 15 in lanes 0 to 7; the others hold anything.
    fn upper(self) -> Self;
    /// Writes lanes 0 to 7 to `out`.
    fn store_low(self, out: &mut [u8; 8]);
}

/// The operations that turn a `%` lane into its octet, for vectors of sixteen lanes and of 32: every byte is classified
/// as a hex digit once, whatever the width, and only the compaction after it works on [`Narrow`](DecodeLanes::Narrow)
/// vectors.
pub(crate) trait DecodeLanes: Vector {
    /// The vector of sixteen lanes that this one consists of.
    type Narrow: Expand + DecodeLanes<Narrow = Self::Narrow>;
    /// The token of the narrow vectors.
    fn narrow(self) -> Self::Narrow;
    /// The vector whose sixteens are those `narrow` gives for 0, 1 and so on, one or two of them.
    fn join(self, narrow: [Self::Narrow; 2]) -> Self;
    /// The sixteen lanes from `16 * k` on.
    fn sixteen(self, k: usize) -> Self::Narrow;
    /// The value of each lane that is an ASCII hex digit. Other lanes give a meaningless value.
    fn hex_value(self) -> Self;
    /// The lanes of `self` from the second on, then the first lane of `next`: what follows each lane by one byte.
    fn one_on(self, next: Self) -> Self;
    /// The lanes of `self` from the third on, then the first two of `next`: what follows each lane by two bytes.
    fn two_on(self, next: Self) -> Self;
    /// `high << 4 | low` in every lane, for lanes that hold nibbles.
    fn pack(high: Self, low: Self) -> Self;
    /// The lanes of `yes` where `mask` is `0xFF`, and of `no` where it is `0x00`.
    fn select(mask: Self, yes: Self, no: Self) -> Self;
}
