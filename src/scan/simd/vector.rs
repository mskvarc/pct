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
    /// The same lanes, of which the compiler no longer knows that a compare made them.
    ///
    /// LLVM takes a lane from a compare for one bit. Where it joins two such lanes, or carries one from a basic block
    /// to the next, it spreads the bit over the lane again, by a shift and a compare, or picks other instructions for
    /// an operation on it. Lanes that are joined or used on both sides of a branch pass through here where that costs a
    /// step.
    #[inline(always)]
    fn opaque(self) -> Self {
        self
    }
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
    /// Lane-wise subtraction, which adds one where `other` is `0xFF`.
    fn less(self, other: Self) -> Self;
    /// The sum of all lanes.
    fn total(self) -> usize;
}

/// `BIT[i] = 1 << (i & 7)`, twice, so that a lookup by the low nibble gives the bit of the low three bits.
pub(crate) const BIT: [u8; 16] = [1, 2, 4, 8, 16, 32, 64, 128, 1, 2, 4, 8, 16, 32, 64, 128];

/// A sixteen-lane vector that can be built from two words, so that input shorter than a vector is read as two words
/// that overlap, with no byte read past its end. Every instruction set the kernels use has it, SSE2 alone included.
pub(crate) trait Words: Vector<Chunk = [u8; 16]> {
    /// The bytes of `low` in lanes 0 to 7 and those of `high` in lanes 8 to 15, in memory order.
    fn words(self, low: u64, high: u64) -> Self;

    /// The bytes of the four words of four, one behind the other, in memory order.
    #[inline(always)]
    fn fours(self, [a, b, c, d]: [u32; 4]) -> Self {
        self.words(u64::from(a) | u64::from(b) << 32, u64::from(c) | u64::from(d) << 32)
    }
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
    /// Lane `i` of the result is lane `index[i]` of `self` for an index below 16, and zero for an index of `0x80` or
    /// more; no other index is given.
    fn pick(self, index: Self) -> Self;
    /// Writes the sixteen lanes to `out`.
    #[inline(always)]
    fn store(self, out: &mut [u8; 16]) {
        #[expect(unsafe_code, reason = "a vector store writes through a pointer")]
        // SAFETY: the array is sixteen writable bytes.
        unsafe {
            self.store_at(out.as_mut_ptr());
        }
    }
    /// Writes the sixteen lanes to the bytes from `out` on.
    ///
    /// # Safety
    ///
    /// The sixteen bytes from `out` on are writable.
    #[expect(unsafe_code, reason = "the callers vouch for the bytes behind the pointer")]
    unsafe fn store_at(self, out: *mut u8);
    /// Writes the lanes to `out` in order, those that the low sixteen bits of `kept` mark as they are and the others as
    /// `%` and two of `digits`, and returns how many bytes that gives. It stores no byte past the 32nd from where the
    /// output of the last eight lanes starts.
    ///
    /// # Safety
    ///
    /// The bytes from `out` on that the lanes before the last eight give, and 32 more, are writable.
    #[expect(unsafe_code, reason = "the callers vouch for the bytes behind the pointer")]
    unsafe fn spell(self, digits: Self, kept: u64, out: *mut u8) -> usize;
    /// [`spell`](Expand::spell) for a caller that also has the lanes that `kept` marks as `0xFF` in `lanes`, for the
    /// instruction sets that spell with fewer steps from them.
    ///
    /// # Safety
    ///
    /// As for [`spell`](Expand::spell).
    #[expect(unsafe_code, reason = "the callers vouch for the bytes behind the pointer")]
    #[inline(always)]
    unsafe fn spell_kept(self, lanes: Self, digits: Self, kept: u64, out: *mut u8) -> usize {
        let _ = lanes;
        // SAFETY: the caller's promise is the same.
        unsafe { self.spell(digits, kept, out) }
    }
    /// [`spell`](Expand::spell) of lanes 0 to 7.
    ///
    /// # Safety
    ///
    /// As for [`spell`](Expand::spell).
    #[expect(unsafe_code, reason = "the callers vouch for the bytes behind the pointer")]
    unsafe fn spell_eight(self, digits: Self, kept: u8, out: *mut u8) -> usize;
}

/// The operations that turn a `%` lane into its octet, for vectors of sixteen lanes and of 32: every byte is classified
/// as a hex digit once, whatever the width, and only the compaction after it works on [`Narrow`](DecodeLanes::Narrow)
/// vectors.
pub(crate) trait DecodeLanes: Vector {
    /// The vector of sixteen lanes that this one consists of.
    type Narrow: Expand + Compact + DecodeLanes<Narrow = Self::Narrow>;
    /// The token of the narrow vectors.
    fn narrow(self) -> Self::Narrow;
    /// The vector whose sixteens are those `narrow` gives for 0, 1 and so on, one or two of them.
    fn join(self, narrow: [Self::Narrow; 2]) -> Self;
    /// The sixteen lanes from `16 * k` on.
    fn sixteen(self, k: usize) -> Self::Narrow;
    /// The value of each lane that is an ASCII hex digit, in its low four bits. Other lanes give a meaningless value,
    /// and so may the other bits.
    fn hex_value(self) -> Self;
    /// The lanes of `self` from the second on, then the first lane of `next`: what follows each lane by one byte.
    fn one_on(self, next: Self) -> Self;
    /// The lanes of `self` from the third on, then the first two of `next`: what follows each lane by two bytes.
    fn two_on(self, next: Self) -> Self;
    /// `high << 4 | low` in every lane, for the values that [`hex_value`](DecodeLanes::hex_value) gives digits.
    fn pack(high: Self, low: Self) -> Self;
    /// The lanes of `yes` where `mask` is `0xFF`, and of `no` where it is `0x00`.
    fn select(mask: Self, yes: Self, no: Self) -> Self;
}

/// What the loop of a decoder needs from a vector of sixteen lanes.
pub(crate) trait Compact: DecodeLanes {
    /// The value of each lane as a hex digit as [`hex_value`](DecodeLanes::hex_value) gives it, and with `checks` in a
    /// form that tells the lanes that are none, which [`both_digits`](Compact::both_digits) reads.
    fn digit(self, checks: bool) -> Self;
    /// `0xFF` where both are digits, of two vectors that [`digit`](Compact::digit) gave with `checks`.
    fn both_digits(first: Self, second: Self) -> Self;
    /// `so_far` with the lanes `self` for which not both `first` and `second` are digits, which only
    /// [`any_fault`](Compact::any_fault) reads.
    fn faults(self, first: Self, second: Self, so_far: Self) -> Self;
    /// Whether [`faults`](Compact::faults) put a lane into `self`.
    fn any_fault(self) -> bool;
    /// The vector of the sixteen bytes from `from` on.
    ///
    /// # Safety
    ///
    /// The sixteen bytes from `from` on are readable.
    #[expect(unsafe_code, reason = "the callers vouch for the bytes behind the pointer")]
    unsafe fn load_at(self, from: *const u8) -> Self;
    /// The lanes one further up, the last lane of `previous` first: what lies one byte before each lane.
    fn before(self, previous: Self) -> Self;
    /// Whether the vector has [`spell_alone`](Compact::spell_alone) and [`decode_alone`](Compact::decode_alone), as
    /// [`Wide::ALONE`](crate::scan::simd::wide::Wide::ALONE) says.
    const ALONE: bool = false;
    /// Writes `%` and two of `digits` for every lane to `out`.
    ///
    /// # Safety
    ///
    /// The 48 bytes from `out` on are writable.
    #[expect(unsafe_code, reason = "the callers vouch for the bytes behind the pointer")]
    #[inline(always)]
    unsafe fn spell_alone(self, digits: Self, out: *mut u8) {
        let _ = (digits, out);
    }
    /// [`Wide::decode_alone`](crate::scan::simd::wide::Wide::decode_alone).
    ///
    /// # Safety
    ///
    /// As there.
    #[expect(unsafe_code, reason = "the callers vouch for the bytes behind the pointers")]
    #[inline(always)]
    unsafe fn decode_alone(self, from: *const u8, octets: usize, checks: bool, out: *mut u8) -> bool {
        let _ = (from, octets, checks, out);
        false
    }
    /// The shuffle that moves the lanes of each half that `dropped`, the masks of the two halves, does not mark to the
    /// start of that half, and zeros after them.
    fn compaction(self, dropped: [u8; 2]) -> Self;
    /// Writes the lanes that `dropped`, the masks of the two halves, does not mark to `out` in order, and returns how
    /// many. It writes no more than eight bytes past them, and none past the sixteenth.
    ///
    /// # Safety
    ///
    /// The sixteen bytes from `out` on are writable.
    #[expect(unsafe_code, reason = "the callers vouch for the bytes behind the pointer")]
    unsafe fn compact(self, dropped: [u8; 2], out: *mut u8) -> usize;
}
