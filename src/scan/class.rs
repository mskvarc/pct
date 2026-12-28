//! The class of bytes a scanner passes over: a bitmap of all 256 bytes, whose first sixteen bytes are also the table of
//! the vector class test.

/// What a scanner does at a byte of `0x80` or above.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum HighBytes {
    /// Every non-ASCII byte stops the scan, so scalar code can look at the character.
    Stop,
    /// Every non-ASCII byte passes.
    Pass,
}

/// The ASCII bytes a class passes: bit `b & 63` of the word `b >> 6` is set when the ASCII byte `b` passes.
///
/// Two fields and not an array. A pair of words goes from function to function in two registers, where an array of
/// sixteen bytes goes through memory, which a caller whose class is a constant would then set up for every call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AsciiBits {
    /// The bytes below 64.
    low: u64,
    /// The bytes from 64 on.
    upper: u64,
}

impl AsciiBits {
    /// The two words in order, which in memory are the table that a vector looks up by `b >> 3`.
    #[inline]
    pub(crate) const fn words(self) -> [u64; 2] {
        [self.low, self.upper]
    }

    /// Whether the class of these ASCII bytes and the treatment `high` of non-ASCII bytes passes `byte`, by the words
    /// in their registers, where [`ScanClass::passes`] reads its table.
    ///
    /// The word is chosen by arithmetic, since a choice between the two of a constant class compiles to a read of
    /// memory that is written for it first.
    #[inline]
    pub(crate) const fn passes(self, byte: u8, high: HighBytes) -> bool {
        let upper = 0u64.wrapping_sub((byte >> 6 & 1) as u64);
        let word = self.low ^ (self.low ^ self.upper) & upper;
        let non_ascii = (byte >> 7) as u64;
        let ascii = word >> (byte & 63) & 1 & (non_ascii ^ 1);
        match high {
            HighBytes::Stop => ascii == 1,
            HighBytes::Pass => ascii | non_ascii == 1,
        }
    }
}

/// The bytes a scanner passes over.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ScanClass {
    /// Bit `b & 63` of word `b >> 6` is set when byte `b` passes: the ASCII bytes in words 0 and 1, and the non-ASCII
    /// bytes in words 2 and 3, all set or all clear as [`HighBytes`] says.
    ///
    /// One load and one shift answer for any byte. A 128-bit ASCII bitmap would take a 128-bit shift, which x86-64 runs
    /// as a double shift and a conditional move, and a branch on ASCII (read in the generated code). Words 0 and 1 in
    /// memory order are byte `b >> 3`, bit `b & 7`, for each ASCII byte `b`: the sixteen-byte table that a vector looks
    /// up by `b >> 3`.
    table: [u64; 4],
}

impl ScanClass {
    /// The class of the ASCII bytes in `bits`, and of the non-ASCII bytes as `high` says.
    #[inline]
    pub(crate) const fn new(bits: u128, high: HighBytes) -> ScanClass {
        let [b0, b1, b2, b3, b4, b5, b6, b7, b8, b9, b10, b11, b12, b13, b14, b15] = bits.to_le_bytes();
        let non_ascii = match high {
            HighBytes::Stop => 0,
            HighBytes::Pass => u64::MAX,
        };
        ScanClass {
            table: [
                u64::from_le_bytes([b0, b1, b2, b3, b4, b5, b6, b7]),
                u64::from_le_bytes([b8, b9, b10, b11, b12, b13, b14, b15]),
                non_ascii,
                non_ascii,
            ],
        }
    }

    /// The class that passes the ASCII bytes `ascii` and treats the non-ASCII bytes as `high` says.
    #[inline]
    pub(crate) const fn from_ascii(ascii: AsciiBits, high: HighBytes) -> ScanClass {
        let [low, upper] = ascii.words();
        let non_ascii = match high {
            HighBytes::Stop => 0,
            HighBytes::Pass => u64::MAX,
        };
        ScanClass {
            table: [low, upper, non_ascii, non_ascii],
        }
    }

    /// The ASCII bitmap: bit `b` is set when the ASCII byte `b` passes.
    #[cfg(test)]
    pub(crate) const fn bits(&self) -> u128 {
        let [low, high, ..] = self.table;
        let [b0, b1, b2, b3, b4, b5, b6, b7] = low.to_le_bytes();
        let [b8, b9, b10, b11, b12, b13, b14, b15] = high.to_le_bytes();
        u128::from_le_bytes([b0, b1, b2, b3, b4, b5, b6, b7, b8, b9, b10, b11, b12, b13, b14, b15])
    }

    /// The ASCII bytes that pass.
    #[inline]
    pub(crate) const fn ascii(&self) -> AsciiBits {
        let [low, upper, ..] = self.table;
        AsciiBits { low, upper }
    }

    /// What happens at non-ASCII bytes.
    #[inline]
    pub(crate) const fn high(&self) -> HighBytes {
        match self.table {
            [_, _, 0, _] => HighBytes::Stop,
            [..] => HighBytes::Pass,
        }
    }

    /// The class with the ASCII bytes `bits` and the same treatment of non-ASCII bytes.
    #[inline]
    pub(crate) const fn with_bits(self, bits: u128) -> ScanClass {
        ScanClass::new(bits, self.high())
    }

    /// The class with non-ASCII bytes treated as `high`.
    #[inline]
    pub(crate) const fn with_high(self, high: HighBytes) -> ScanClass {
        ScanClass::from_ascii(self.ascii(), high)
    }

    /// The class with the ASCII byte `byte` too.
    #[inline]
    pub(crate) const fn with_byte(self, byte: u8) -> ScanClass {
        let [low, upper, rest @ ..] = self.table;
        let (low, upper) = match byte {
            0..=63 => (low | 1 << byte, upper),
            64..=127 => (low, upper | 1 << (byte - 64)),
            128.. => (low, upper),
        };
        let [high, _] = rest;
        ScanClass {
            table: [low, upper, high, high],
        }
    }

    /// The class without the ASCII byte `byte`.
    #[inline]
    pub(crate) const fn without(self, byte: u8) -> ScanClass {
        let [low, upper, rest @ ..] = self.table;
        let (low, upper) = match byte {
            0..=63 => (low & !(1 << byte), upper),
            64..=127 => (low, upper & !(1 << (byte - 64))),
            128.. => (low, upper),
        };
        let [high, _] = rest;
        ScanClass {
            table: [low, upper, high, high],
        }
    }

    /// Whether `byte` passes.
    #[inline]
    pub(crate) const fn passes(&self, byte: u8) -> bool {
        #[expect(clippy::indexing_slicing, reason = "`byte >> 6` is at most 3, so the index is in range")]
        let word = self.table[(byte >> 6) as usize];
        word >> (byte & 63) & 1 != 0
    }
}

#[cfg(test)]
mod tests {
    use crate::scan::{HighBytes, ScanClass};

    #[test]
    fn the_vector_table_agrees_with_the_bitmap_for_every_byte() {
        let bitmaps = [0, u128::MAX, 0x07FF_FFFE_87FF_FFFE_03FF_6000_0000_0000, 1 << 0x7F | 1];
        for bits in bitmaps {
            let class = ScanClass::new(bits, HighBytes::Stop);
            let [low, high] = class.ascii().words();
            let table = (u128::from(high) << 64 | u128::from(low)).to_le_bytes();
            for byte in 0..=255u8 {
                let by_table = byte.is_ascii() && table[usize::from(byte >> 3)] >> (byte & 7) & 1 != 0;
                assert_eq!(by_table, class.passes(byte), "{bits:#x} {byte:#x}");
            }
        }
    }

    #[test]
    fn a_derived_class_equals_the_class_built_from_its_bits() {
        let bitmaps = [0, u128::MAX, 0x07FF_FFFE_87FF_FFFE_03FF_6000_0000_0000, 1 << 0x7F | 1, 0x5555_5555 << 40];
        for from in bitmaps {
            for to in bitmaps {
                assert_eq!(
                    ScanClass::new(from, HighBytes::Pass).with_bits(to),
                    ScanClass::new(to, HighBytes::Pass),
                    "{from:#x} {to:#x}"
                );
            }
        }
    }

    #[test]
    fn scalar_table_agrees_with_the_bitmap_and_the_policy_for_every_byte() {
        let bitmaps = [0, u128::MAX, 0x07FF_FFFE_87FF_FFFE_03FF_6000_0000_0000, 1 << 0x7F | 1, 1 << 63 | 1 << 64];
        for bits in bitmaps {
            for high in [HighBytes::Stop, HighBytes::Pass] {
                for class in [
                    ScanClass::new(bits, high),
                    ScanClass::new(!bits, high).with_bits(bits),
                    ScanClass::new(bits, HighBytes::Stop).with_high(high),
                ] {
                    assert_eq!(class.bits(), bits);
                    for byte in 0..=255u8 {
                        let expected = if byte.is_ascii() { bits >> byte & 1 != 0 } else { high == HighBytes::Pass };
                        assert_eq!(class.passes(byte), expected, "{bits:#x} {high:?} {byte:#x}");
                    }
                }
            }
        }
    }
}
