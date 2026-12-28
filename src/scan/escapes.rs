//! What the escaping scanners write for each byte: the class of bytes copied as they are, the hex digits, and the
//! spelling of a space.

use crate::{
    HexCase,
    hex,
    scan::{AsciiBits, HighBytes, ScanClass, count_stops},
};

/// How the escaping scanners write an encoder's output: the bytes that stay as they are, the case of the hex digits of
/// the others, and whether a space becomes `+`.
///
/// This covers every encoder whose output for a byte depends on that byte alone. An encoder that keeps a `%` only when
/// two hex digits follow, or keeps some non-ASCII characters and not others, looks at the bytes around and escapes
/// without the scanners.
#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug))]
pub(crate) struct Escapes {
    /// The bytes copied as they are.
    class: ScanClass,
    /// What every byte becomes when not copied, as [`Spelling::words`] gives it.
    words: &'static [u32; 256],
    /// The fate of non-ASCII bytes, the case of the hex digits and whether a space becomes `+`.
    spelling: Spelling,
}

/// What the escaping of short input needs beside the ASCII bytes of its class, small enough to go in one register: the
/// fate of non-ASCII bytes, the case of the hex digits and whether a space becomes `+`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Spelling {
    /// Whether non-ASCII bytes are copied.
    pub(crate) high: HighBytes,
    /// The case of the hex digits.
    pub(crate) case: HexCase,
    /// Whether a space becomes `+`.
    pub(crate) plus: bool,
}

impl Spelling {
    /// For every byte, what it becomes when not copied, in the low three bytes in memory order, and the length of that
    /// in the top byte: `%HH` and 3, or `+` and 1 for a space written so.
    #[inline]
    pub(crate) const fn words(self) -> &'static [u32; 256] {
        match (self.case, self.plus) {
            (HexCase::Upper, false) => &UPPER,
            (HexCase::Lower, false) => &LOWER,
            (HexCase::Upper, true) => &UPPER_PLUS,
            (HexCase::Lower, true) => &LOWER_PLUS,
        }
    }
}

/// The escape of every byte with upper-case digits.
static UPPER: [u32; 256] = words(HexCase::Upper, false);
/// The escape of every byte with lower-case digits.
static LOWER: [u32; 256] = words(HexCase::Lower, false);
/// The escape of every byte with upper-case digits, a space written as `+`.
static UPPER_PLUS: [u32; 256] = words(HexCase::Upper, true);
/// The escape of every byte with lower-case digits, a space written as `+`.
static LOWER_PLUS: [u32; 256] = words(HexCase::Lower, true);

/// The table of [`Spelling::words`] for `case`, with a space written as `+` when `plus` says.
const fn words(case: HexCase, plus: bool) -> [u32; 256] {
    let mut table = [0; 256];
    let mut rest = table.as_mut_slice();
    let mut byte = 0u8;
    while let [word, tail @ ..] = rest {
        *word = if plus && byte == b' ' {
            u32::from_le_bytes([b'+', 0, 0, 1])
        } else {
            let [percent, hi, lo] = hex::encode_byte(byte, case);
            u32::from_le_bytes([percent, hi, lo, 3])
        };
        byte = byte.wrapping_add(1);
        rest = tail;
    }
    table
}

impl Escapes {
    /// The escaping that copies the bytes of `class`, writes hex digits in `case` and a space as `+` when `plus` says.
    /// Writing a space as `+` takes the space and the `+` out of the class, as the encoder's class leaves them out, so
    /// that every scanner agrees on them.
    #[inline]
    pub(crate) const fn new(class: ScanClass, case: HexCase, plus: bool) -> Escapes {
        let class = if plus { class.without(b' ').without(b'+') } else { class };
        let spelling = Spelling {
            high: class.high(),
            case,
            plus,
        };
        Escapes {
            class,
            words: spelling.words(),
            spelling,
        }
    }

    /// The escaping whose class has the ASCII bytes `ascii` and the rest of `spelling`.
    #[inline]
    pub(crate) const fn from_short(ascii: AsciiBits, spelling: Spelling) -> Escapes {
        Escapes::new(ScanClass::from_ascii(ascii, spelling.high), spelling.case, spelling.plus)
    }

    /// The ASCII bytes of the class and the rest of the escaping, as the escaping of short input takes them.
    #[inline]
    pub(crate) const fn short(&self) -> (AsciiBits, Spelling) {
        (self.class.ascii(), self.spelling)
    }

    /// The bytes copied as they are.
    pub(crate) const fn class(&self) -> &ScanClass {
        &self.class
    }

    /// The length of the output for `src`: three bytes for each byte escaped, one for each byte copied and for a space
    /// written as `+`, which is counted with the bytes copied, in the same pass. Inlined with the count of short input,
    /// so that it takes a constant encoder's class in registers.
    #[expect(clippy::inline_always, reason = "see above")]
    #[inline(always)]
    pub(crate) fn output_len(&self, src: &[u8]) -> usize {
        let class = if self.spelling.plus { self.class.with_byte(b' ') } else { self.class };
        src.len().saturating_add(count_stops(src, &class).saturating_mul(2))
    }

    /// What `byte` becomes, in the low three bytes in memory order, with its length in the top byte.
    #[inline]
    pub(crate) fn word(&self, byte: u8) -> u32 {
        #[expect(clippy::indexing_slicing, reason = "a byte indexes one of the 256 entries")]
        let escape = self.words[usize::from(byte)];
        if self.class.passes(byte) { u32::from(byte) | 1 << 24 } else { escape }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        HexCase,
        hex,
        scan::{Escapes, HighBytes, ScanClass},
    };

    #[test]
    fn every_byte_is_copied_escaped_or_a_plus() {
        let class = ScanClass::new(1 << b'a' | 1 << b'+', HighBytes::Pass);
        for case in [HexCase::Upper, HexCase::Lower] {
            for plus in [false, true] {
                let escapes = Escapes::new(class, case, plus);
                for byte in 0..=255u8 {
                    let [first, second, third, len] = escapes.word(byte).to_le_bytes();
                    let spelled = &[first, second, third][..usize::from(len)];
                    let spelled_hex = hex::encode_byte(byte, case);
                    let expected: &[u8] = match byte {
                        b' ' if plus => b"+",
                        b'+' if plus => &spelled_hex,
                        b'a' | b'+' | 0x80.. => &[byte],
                        _ => &spelled_hex,
                    };
                    assert_eq!(spelled, expected, "{byte:#x} {case:?} {plus}");
                }
            }
        }
    }
}
