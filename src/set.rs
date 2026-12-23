//! Character classes: which characters stay as they are when encoding, and which a validator accepts unescaped.
//!
//! A set is a plain `Copy` value rather than a trait, so sets can be built at runtime, compared and combined, and
//! every scanner reads the same tables whatever the set.

#[cfg(any(feature = "alloc", test))]
use crate::hex;
use crate::{
    Encoder,
    rfc3987::{is_bidi_format, is_iprivate, is_ucschar},
    scan::{HighBytes, ScanClass},
    utf8::escaped_char_at,
};
use core::fmt;

/// What a [`Set`] does with characters outside ASCII.
///
/// The policies nest: every character [`Ucschar`](NonAscii::Ucschar) keeps, [`UcscharOrPrivate`](NonAscii::UcscharOrPrivate)
/// keeps too, and [`Keep`](NonAscii::Keep) keeps every character. [`Set::union`] takes the wider policy and
/// [`Set::intersection`] the narrower one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum NonAscii {
    /// Every non-ASCII character is escaped, as in URIs, WHATWG URLs and HTTP.
    #[default]
    Escape,
    /// RFC 3987 `ucschar` stays; every other non-ASCII character is escaped. The bidirectional formatting characters
    /// U+200E, U+200F and U+202A to U+202E are `ucschar` in the grammar, but RFC 3987 section 4.1 forbids them in an
    /// IRI, so they are escaped.
    Ucschar,
    /// RFC 3987 `ucschar / iprivate`, which only `iquery` allows, without the bidirectional formatting characters.
    UcscharOrPrivate,
    /// Every non-ASCII character stays, as in HTML multipart field names.
    Keep,
}

/// The characters that stay as they are when encoding, and that [`Pct::new_in`](crate::Pct::new_in) accepts unescaped.
///
/// A set has an ASCII part and a [`NonAscii`] policy for everything else. `%` is never a member: whether a `%` of the
/// input survives encoding is the [`Encoder`]'s [`Percent`](crate::Percent) policy, because RFC 6570 keeps a `%` only
/// when two hex digits follow it. Adding `%` or a byte of `0x80` or above changes nothing.
///
/// ```
/// use pct::{NonAscii, Set, rfc3986};
///
/// const DIGITS: Set = Set::EMPTY.add_range(b'0', b'9');
/// const HEX: Set = DIGITS.add_range(b'A', b'F').add_range(b'a', b'f');
/// assert!(HEX.contains(b'c') && !HEX.contains(b'g'));
///
/// assert_eq!(rfc3986::SEGMENT.add(b'/'), rfc3986::PATH);
///
/// let iri = rfc3986::PATH.with_non_ascii(NonAscii::Ucschar);
/// assert!(iri.contains_char('é') && !rfc3986::PATH.contains_char('é'));
/// ```
/// The default is [`Set::EMPTY`].
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Set {
    /// The ASCII members: bit `b & 63` of word `b >> 6` is set when byte `b` is one. Two words rather than a `u128`,
    /// whose alignment of 16 would double the size of a set on x86-64; a set travels by value inside every encoder.
    ascii: [u64; 2],
    /// What happens to characters outside ASCII.
    non_ascii: NonAscii,
}

/// The bit of `%` in an ASCII bitmap.
const PERCENT: u128 = 1 << b'%';

/// How the scanners treat bytes of `0x80` or above under the policy `non_ascii`.
#[inline]
const fn high_bytes(non_ascii: NonAscii) -> HighBytes {
    match non_ascii {
        NonAscii::Keep => HighBytes::Pass,
        NonAscii::Escape | NonAscii::Ucschar | NonAscii::UcscharOrPrivate => HighBytes::Stop,
    }
}

impl Set {
    /// No characters: everything is escaped.
    pub const EMPTY: Set = Set::from_bits(0, NonAscii::Escape);

    /// Every ASCII character except `%`; non-ASCII characters are escaped.
    pub const ALL_ASCII: Set = Set::from_bits(!PERCENT, NonAscii::Escape);

    /// The set of the ASCII bytes in `bits`, `%` left out, with the policy `non_ascii`.
    #[inline]
    const fn from_bits(bits: u128, non_ascii: NonAscii) -> Set {
        let [b0, b1, b2, b3, b4, b5, b6, b7, b8, b9, b10, b11, b12, b13, b14, b15] = (bits & !PERCENT).to_le_bytes();
        Set {
            ascii: [
                u64::from_le_bytes([b0, b1, b2, b3, b4, b5, b6, b7]),
                u64::from_le_bytes([b8, b9, b10, b11, b12, b13, b14, b15]),
            ],
            non_ascii,
        }
    }

    /// The ASCII members as a bitmap: bit `b` is set when byte `b` is one.
    #[inline]
    pub(crate) const fn bits(&self) -> u128 {
        let [low, high] = self.ascii;
        let [b0, b1, b2, b3, b4, b5, b6, b7] = low.to_le_bytes();
        let [b8, b9, b10, b11, b12, b13, b14, b15] = high.to_le_bytes();
        u128::from_le_bytes([b0, b1, b2, b3, b4, b5, b6, b7, b8, b9, b10, b11, b12, b13, b14, b15])
    }

    /// The set of the ASCII bytes in `chars`; `%` and bytes of `0x80` or above are left out.
    ///
    /// ```
    /// use pct::Set;
    ///
    /// const SIGNS: Set = Set::from_ascii(b"+-%");
    /// assert!(SIGNS.contains(b'+') && SIGNS.contains(b'-'));
    /// assert!(!SIGNS.contains(b'%'));
    /// ```
    #[must_use]
    pub const fn from_ascii(chars: &[u8]) -> Set {
        let mut set = Set::EMPTY;
        let mut rest = chars;
        while let [byte, tail @ ..] = rest {
            set = set.add(*byte);
            rest = tail;
        }
        set
    }

    /// The set with `byte` added, unless it is `%` or not ASCII.
    ///
    /// ```
    /// use pct::{Set, rfc3986};
    ///
    /// assert_eq!(rfc3986::SEGMENT.add(b'/'), rfc3986::PATH);
    /// assert_eq!(Set::EMPTY.add(b'%'), Set::EMPTY);
    /// ```
    #[must_use]
    pub const fn add(self, byte: u8) -> Set {
        self.add_range(byte, byte)
    }

    /// The set with the bytes `first..=last` added, except `%` and bytes of `0x80` or above.
    ///
    /// ```
    /// use pct::Set;
    ///
    /// let lower = Set::EMPTY.add_range(b'a', b'z');
    /// assert!(lower.contains(b'q') && !lower.contains(b'Q'));
    /// assert_eq!(Set::EMPTY.add_range(b'$', b'&'), Set::from_ascii(b"$&"));
    /// ```
    #[must_use]
    pub const fn add_range(self, first: u8, last: u8) -> Set {
        let mut bits = self.bits();
        let mut byte = first;
        while byte <= last && byte.is_ascii() {
            bits |= 1 << byte;
            byte += 1;
        }
        Set::from_bits(bits, self.non_ascii)
    }

    /// The set without `byte`. Removing a byte that is not a member changes nothing.
    ///
    /// ```
    /// use pct::rfc3986;
    ///
    /// assert_eq!(rfc3986::PATH.remove(b'/'), rfc3986::SEGMENT);
    /// assert_eq!(rfc3986::PATH.remove(b'%'), rfc3986::PATH);
    /// ```
    #[must_use]
    pub const fn remove(self, byte: u8) -> Set {
        match 1u128.checked_shl(byte as u32) {
            Some(bit) => Set::from_bits(self.bits() & !bit, self.non_ascii),
            None => self,
        }
    }

    /// The characters in either set, with the wider [`NonAscii`] policy.
    ///
    /// ```
    /// use pct::{NonAscii, Set};
    ///
    /// let digits = Set::EMPTY.add_range(b'0', b'9');
    /// let letters = Set::EMPTY
    ///     .add_range(b'a', b'z')
    ///     .with_non_ascii(NonAscii::Keep);
    /// let both = digits.union(letters);
    /// assert!(both.contains(b'7') && both.contains(b'k'));
    /// assert_eq!(both.non_ascii(), NonAscii::Keep);
    /// ```
    #[must_use]
    pub const fn union(self, other: Set) -> Set {
        let non_ascii = if (other.non_ascii as u8) > (self.non_ascii as u8) {
            other.non_ascii
        } else {
            self.non_ascii
        };
        Set::from_bits(self.bits() | other.bits(), non_ascii)
    }

    /// The characters in both sets, with the narrower [`NonAscii`] policy.
    ///
    /// ```
    /// use pct::{NonAscii, Set};
    ///
    /// let hex = Set::from_ascii(b"0123456789ABCDEFabcdef");
    /// let upper = Set::EMPTY
    ///     .add_range(b'A', b'Z')
    ///     .with_non_ascii(NonAscii::Keep);
    /// let upper_hex = hex.intersection(upper);
    /// assert_eq!(upper_hex, Set::from_ascii(b"ABCDEF"));
    /// assert_eq!(upper_hex.non_ascii(), NonAscii::Escape);
    /// ```
    #[must_use]
    pub const fn intersection(self, other: Set) -> Set {
        let non_ascii = if (other.non_ascii as u8) < (self.non_ascii as u8) {
            other.non_ascii
        } else {
            self.non_ascii
        };
        Set::from_bits(self.bits() & other.bits(), non_ascii)
    }

    /// The ASCII characters not in the set, `%` excepted, with the same [`NonAscii`] policy.
    ///
    /// WHATWG URL defines the characters to escape rather than the ones to keep, so its sets are built with this.
    ///
    /// ```
    /// use pct::Set;
    ///
    /// let kept = Set::from_ascii(b" \"#<>").complement();
    /// assert!(kept.contains(b'/') && !kept.contains(b'#'));
    /// assert!(!kept.contains(b'%'));
    /// ```
    #[must_use]
    pub const fn complement(self) -> Set {
        Set::from_bits(!self.bits(), self.non_ascii)
    }

    /// The set with the policy `non_ascii` for characters outside ASCII.
    ///
    /// ```
    /// use pct::{NonAscii, rfc3986};
    ///
    /// let ipath = rfc3986::PATH.with_non_ascii(NonAscii::Ucschar);
    /// assert_eq!(
    ///     ipath.encoder().encode("/café\u{200E}").to_string(),
    ///     "/café%E2%80%8E"
    /// );
    /// ```
    #[must_use]
    pub const fn with_non_ascii(self, non_ascii: NonAscii) -> Set {
        Set::from_bits(self.bits(), non_ascii)
    }

    /// The policy for characters outside ASCII.
    ///
    /// ```
    /// use pct::{NonAscii, rfc3986, rfc3987};
    ///
    /// assert_eq!(rfc3986::PATH.non_ascii(), NonAscii::Escape);
    /// assert_eq!(rfc3987::IUNRESERVED.non_ascii(), NonAscii::Ucschar);
    /// ```
    #[must_use]
    pub const fn non_ascii(&self) -> NonAscii {
        self.non_ascii
    }

    /// Whether the ASCII byte `byte` is a member. A byte of `0x80` or above is not a character on its own and is never a
    /// member; [`contains_char`](Set::contains_char) answers for characters.
    ///
    /// ```
    /// use pct::rfc3986;
    ///
    /// assert!(rfc3986::UNRESERVED.contains(b'~'));
    /// assert!(!rfc3986::UNRESERVED.contains(b'/'));
    /// assert!(!rfc3986::UNRESERVED.contains(0xC3));
    /// ```
    #[must_use]
    #[inline]
    pub const fn contains(&self, byte: u8) -> bool {
        #[expect(clippy::indexing_slicing, reason = "`byte >> 6` is 0 or 1 for an ASCII byte")]
        let word = if byte.is_ascii() { self.ascii[(byte >> 6) as usize] } else { 0 };
        word >> (byte & 63) & 1 != 0
    }

    /// Whether `c` is a member: the ASCII part decides for ASCII, the [`NonAscii`] policy for everything else.
    ///
    /// ```
    /// use pct::{NonAscii, rfc3986};
    ///
    /// let iri = rfc3986::UNRESERVED.with_non_ascii(NonAscii::Ucschar);
    /// assert!(iri.contains_char('~') && iri.contains_char('ž'));
    /// assert!(!iri.contains_char('\u{E000}'));
    /// assert!(
    ///     rfc3986::UNRESERVED
    ///         .with_non_ascii(NonAscii::UcscharOrPrivate)
    ///         .contains_char('\u{E000}')
    /// );
    /// ```
    #[must_use]
    pub const fn contains_char(&self, c: char) -> bool {
        let code = c as u32;
        if code < 0x80 {
            return self.bits() >> code & 1 != 0;
        }
        match self.non_ascii {
            NonAscii::Escape => false,
            NonAscii::Ucschar => is_ucschar(c) && !is_bidi_format(c),
            NonAscii::UcscharOrPrivate => (is_ucschar(c) || is_iprivate(c)) && !is_bidi_format(c),
            NonAscii::Keep => true,
        }
    }

    /// An [`Encoder`] that keeps this set, with upper-case hex digits, `%` escaped, and a space kept or escaped as the
    /// set says.
    ///
    /// ```
    /// use pct::rfc3986;
    ///
    /// assert_eq!(
    ///     rfc3986::SEGMENT.encoder().encode("a/b c").to_string(),
    ///     "a%2Fb%20c"
    /// );
    /// ```
    #[must_use]
    #[inline]
    pub const fn encoder(self) -> Encoder {
        Encoder::new(self)
    }

    /// The character that the escapes at `bytes[at]` spell, with the length of those escapes, when a decoder writes it as
    /// it is: an ASCII member, or a member that a run of escapes spells in strict UTF-8 (no overlong form, no surrogate).
    /// The bidirectional formatting characters of RFC 3987 section 4.1 are never decoded, whatever the policy.
    #[cfg(any(feature = "alloc", test))]
    #[inline]
    pub(crate) fn decodable_at(&self, bytes: &[u8], at: usize) -> Option<(char, usize)> {
        self.decodable(hex::escape_at(bytes, at)?, bytes, at)
    }

    /// [`decodable_at`](Set::decodable_at) for a valid escape at `bytes[at]` that the caller has already read as
    /// `octet`, so that its digits are not read twice. Inlined, the normalizer's check of a URL took 4,646 instructions
    /// where a call that read the digits again took 5,412 (x86-64, the measurement of 2026-12-20).
    #[inline]
    pub(crate) fn decodable(&self, octet: u8, bytes: &[u8], at: usize) -> Option<(char, usize)> {
        if octet.is_ascii() {
            return self.contains(octet).then_some((char::from(octet), 3));
        }
        let (c, len) = escaped_char_at(octet, bytes, at)?;
        (self.contains_char(c) && !is_bidi_format(c)).then_some((c, len))
    }

    /// Whether a non-ASCII character needs a decision of its own, because the policy keeps some characters and not
    /// others.
    #[inline]
    pub(crate) const fn decides_per_char(&self) -> bool {
        match self.non_ascii {
            NonAscii::Ucschar | NonAscii::UcscharOrPrivate => true,
            NonAscii::Escape | NonAscii::Keep => false,
        }
    }

    /// The class the scanners pass over: the ASCII members, and every non-ASCII byte when the policy keeps them all.
    #[inline]
    pub(crate) const fn scan_class(&self) -> ScanClass {
        ScanClass::new(self.bits(), high_bytes(self.non_ascii))
    }
}

// Written by hand: a derive would print the bitmap as two numbers, where a reader wants the members.
impl fmt::Debug for Set {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Set")
            .field("ascii", &Members(self.bits()))
            .field("non_ascii", &self.non_ascii)
            .finish()
    }
}

/// An ASCII bitmap shown as its members, with runs of three or more written as a range such as `0-9`. A member `-` is
/// written first and on its own, as in the brackets of a regular expression, so that every other `-` is a range:
/// `+`, `-` and `.` show as `-+.`, never as `+-.`, which would read as the range from `+` to `.`.
struct Members(u128);

impl fmt::Debug for Members {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let member = |byte: u8| byte.is_ascii() && byte != b'-' && self.0 >> byte & 1 != 0;
        f.write_str("\"")?;
        if self.0 >> b'-' & 1 != 0 {
            f.write_str("-")?;
        }
        let mut byte = 0u8;
        while byte.is_ascii() {
            if !member(byte) {
                byte += 1;
                continue;
            }
            let first = byte;
            while member(byte + 1) {
                byte += 1;
            }
            write_member(f, first)?;
            match byte - first {
                0 => {}
                1 => write_member(f, byte)?,
                2.. => {
                    f.write_str("-")?;
                    write_member(f, byte)?;
                }
            }
            byte += 1;
        }
        f.write_str("\"")
    }
}

/// Writes `byte` as it appears inside a string literal: a quote is escaped and an apostrophe is not.
fn write_member(f: &mut fmt::Formatter<'_>, byte: u8) -> fmt::Result {
    match byte {
        b'\'' => f.write_str("'"),
        other => write!(f, "{}", char::from(other).escape_debug()),
    }
}

#[cfg(test)]
mod tests {
    use crate::{NonAscii, Set, http, rfc3986};

    #[test]
    fn percent_is_never_a_member() {
        assert!(!Set::ALL_ASCII.contains(b'%'));
        assert!(!Set::EMPTY.complement().contains(b'%'));
        assert!(!Set::EMPTY.add(b'%').contains(b'%'));
        assert_eq!(Set::EMPTY.add_range(0, 127), Set::ALL_ASCII);
        assert_eq!(Set::ALL_ASCII.union(Set::ALL_ASCII), Set::ALL_ASCII);
        assert_eq!(Set::default(), Set::EMPTY);
    }

    #[test]
    fn non_ascii_bytes_are_never_members() {
        assert_eq!(Set::EMPTY.add(0x80), Set::EMPTY);
        assert_eq!(Set::EMPTY.add_range(0x7E, 0xFF), Set::from_ascii(b"~\x7F"));
        assert_eq!(Set::ALL_ASCII.remove(0xFF), Set::ALL_ASCII);
        assert!(!Set::ALL_ASCII.with_non_ascii(NonAscii::Keep).contains(0xC3));
    }

    #[test]
    fn algebra_combines_members_and_policies() {
        let a = Set::from_ascii(b"abc");
        let b = Set::from_ascii(b"bcd").with_non_ascii(NonAscii::Keep);
        assert_eq!(a.union(b), Set::from_ascii(b"abcd").with_non_ascii(NonAscii::Keep));
        assert_eq!(a.intersection(b), Set::from_ascii(b"bc"));
        assert_eq!(a.complement().complement(), a);
        assert_eq!(a.remove(b'a'), Set::from_ascii(b"bc"));
        assert_eq!(Set::EMPTY.add_range(b'x', b'z'), Set::from_ascii(b"xyz"));
        assert_eq!(Set::EMPTY.add_range(b'z', b'x'), Set::EMPTY);
    }

    #[test]
    fn non_ascii_policies_decide_characters() {
        assert!(!Set::EMPTY.contains_char('é'));
        assert!(Set::EMPTY.with_non_ascii(NonAscii::Keep).contains_char('\u{200E}'));
        let ucschar = Set::EMPTY.with_non_ascii(NonAscii::Ucschar);
        assert!(ucschar.contains_char('é') && ucschar.contains_char('\u{10000}'));
        for c in ['\u{85}', '\u{E000}', '\u{200E}', '\u{202E}', '\u{FFFE}', '\u{FFFF}', '\u{E0FFF}'] {
            assert!(!ucschar.contains_char(c), "{c:?}");
        }
        let private = Set::EMPTY.with_non_ascii(NonAscii::UcscharOrPrivate);
        assert!(private.contains_char('\u{E000}') && private.contains_char('\u{10FFFD}') && !private.contains_char('\u{202A}'));
    }

    #[test]
    fn escapes_decode_only_to_members_and_never_to_bidi_formatting() {
        let any = rfc3986::UNRESERVED.with_non_ascii(NonAscii::Keep);
        assert_eq!(any.decodable_at(b"x%41", 1), Some(('A', 3)));
        assert_eq!(any.decodable_at(b"%2F", 0), None);
        assert_eq!(any.decodable_at(b"%c3%a9", 0), Some(('é', 6)));
        assert_eq!(any.decodable_at(b"%E2%80%8E", 0), None);
        assert_eq!(any.decodable_at(b"%C0%AF%C3", 0), None);
        assert_eq!(rfc3986::UNRESERVED.decodable_at(b"%C3%A9", 0), None);
    }

    #[test]
    fn debug_lists_members_as_ranges() {
        assert_eq!(format!("{:?}", rfc3986::UNRESERVED), r#"Set { ascii: "-.0-9A-Z_a-z~", non_ascii: Escape }"#);
        assert_eq!(format!("{:?}", Set::from_ascii(b"\x00\x7F")), r#"Set { ascii: "\0\u{7f}", non_ascii: Escape }"#);
        assert!(format!("{:?}", http::TCHAR).starts_with(r#"Set { ascii: "-!#$&'*+.0-9A-Z^-z|~""#));
        assert_eq!(format!("{:?}", Set::from_ascii(b",-./")), r#"Set { ascii: "-,./", non_ascii: Escape }"#);
        assert_eq!(format!("{:?}", Set::from_ascii(b"+,.")), r#"Set { ascii: "+,.", non_ascii: Escape }"#);
    }
}
