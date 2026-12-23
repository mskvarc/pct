//! How to write escapes: the [`Encoder`] and the policies it combines.
//!
//! RFC 3986, RFC 6570, WHATWG URL, HTML forms and RFC 9651 differ in exactly four choices (the set kept, the hex case,
//! the fate of `%` and the spelling of a space), so an encoder is those four values.

mod encoded;
mod output;

pub use crate::encoder::encoded::Encoded;
pub(crate) use crate::encoder::output::{Composite, Output};
use crate::{BufferTooSmall, Set, scan::ScanClass};
#[cfg(feature = "alloc")]
use alloc::string::String;

/// The case of the hex digits an encoder writes. RFC 3986 section 2.1 recommends upper case and RFC 9651 Display
/// Strings require lower case; decoding accepts both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HexCase {
    /// `%C3%A9`.
    #[default]
    Upper,
    /// `%c3%a9`.
    Lower,
}

/// What an encoder does with a `%` of its input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Percent {
    /// Every `%` becomes `%25`, so decoding gives the input back (RFC 3986 section 2.4, and the WHATWG component and
    /// form sets).
    #[default]
    Escape,
    /// A `%HH` of the input is copied and any other `%` becomes `%25`. This is the "U+R" expansion of RFC 6570 section
    /// 3.2.1, and with [`Space::FromSet`] it makes encoding idempotent; with [`Space::Plus`] a second pass escapes the
    /// `+` the first one wrote.
    KeepEscapes,
    /// Every `%` is copied, even one that starts no escape, as the WHATWG URL parser's path, query and fragment sets do.
    Keep,
}

/// How an encoder writes a space.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Space {
    /// The set decides, as for any other character: kept when it is a member, `%20` otherwise.
    #[default]
    FromSet,
    /// A space becomes `+`, as `application/x-www-form-urlencoded` writes it, and a `+` of the input is always escaped
    /// so that decoding can tell the two apart.
    Plus,
}

/// How to percent-encode: a [`Set`] of characters that stay as they are, the [`HexCase`] of escapes, the [`Percent`]
/// policy and the [`Space`] spelling.
///
/// ```
/// use pct::{HexCase, Percent, rfc3986};
///
/// let query = rfc3986::QUERY.encoder();
/// assert_eq!(query.encode("a b&c=100%").to_string(), "a%20b&c=100%25");
///
/// let template = query
///     .with_percent(Percent::KeepEscapes)
///     .with_hex_case(HexCase::Lower);
/// assert_eq!(template.encode("%41 é %").to_string(), "%41%20%c3%a9%20%25");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Encoder {
    /// Characters that stay as they are.
    set: Set,
    /// Case of the hex digits written.
    case: HexCase,
    /// What happens to `%`.
    percent: Percent,
    /// How a space is written.
    space: Space,
}

impl Encoder {
    /// An encoder that keeps `set`, with upper-case hex digits, `%` escaped and a space decided by the set.
    #[must_use]
    #[inline]
    pub const fn new(set: Set) -> Encoder {
        Encoder::from_parts(set, HexCase::Upper, Percent::Escape, Space::FromSet)
    }

    /// The encoder of the four policies.
    #[inline]
    const fn from_parts(set: Set, case: HexCase, percent: Percent, space: Space) -> Encoder {
        Encoder { set, case, percent, space }
    }

    /// The encoder with hex digits in `case`.
    ///
    /// ```
    /// use pct::{HexCase, rfc3986};
    ///
    /// let lower = rfc3986::SEGMENT.encoder().with_hex_case(HexCase::Lower);
    /// assert_eq!(lower.encode("é").to_string(), "%c3%a9");
    /// ```
    #[must_use]
    #[inline]
    pub const fn with_hex_case(self, case: HexCase) -> Encoder {
        Encoder::from_parts(self.set, case, self.percent, self.space)
    }

    /// The encoder with the `%` policy `percent`.
    ///
    /// ```
    /// use pct::{Percent, rfc3986};
    ///
    /// let encoder = rfc3986::PATH.encoder();
    /// assert_eq!(encoder.encode("100%/%41").to_string(), "100%25/%2541");
    /// assert_eq!(
    ///     encoder
    ///         .with_percent(Percent::KeepEscapes)
    ///         .encode("100%/%41")
    ///         .to_string(),
    ///     "100%25/%41"
    /// );
    /// assert_eq!(
    ///     encoder
    ///         .with_percent(Percent::Keep)
    ///         .encode("100%/%41")
    ///         .to_string(),
    ///     "100%/%41"
    /// );
    /// ```
    #[must_use]
    #[inline]
    pub const fn with_percent(self, percent: Percent) -> Encoder {
        Encoder::from_parts(self.set, self.case, percent, self.space)
    }

    /// The encoder writing a space as `space` says.
    ///
    /// ```
    /// use pct::{Space, rfc3986};
    ///
    /// let encoder = rfc3986::UNRESERVED.encoder();
    /// assert_eq!(encoder.encode("a b+c").to_string(), "a%20b%2Bc");
    /// assert_eq!(
    ///     encoder.with_space(Space::Plus).encode("a b+c").to_string(),
    ///     "a+b%2Bc"
    /// );
    /// ```
    #[must_use]
    #[inline]
    pub const fn with_space(self, space: Space) -> Encoder {
        Encoder::from_parts(self.set, self.case, self.percent, space)
    }

    /// The characters that stay as they are.
    #[must_use]
    pub const fn set(&self) -> &Set {
        &self.set
    }

    /// The case of the hex digits written.
    #[must_use]
    pub const fn hex_case(&self) -> HexCase {
        self.case
    }

    /// What happens to `%`.
    #[must_use]
    pub const fn percent(&self) -> Percent {
        self.percent
    }

    /// How a space is written.
    #[must_use]
    pub const fn space(&self) -> Space {
        self.space
    }

    /// The bytes copied without a closer look: the set's members, without a space and `+` when a space becomes `+`,
    /// and with `%` when every `%` is kept. Derived where it is needed, so that an encoder is small enough to copy
    /// and, when it is a constant, folds away.
    #[inline]
    pub(crate) const fn scan(&self) -> ScanClass {
        let mut bits = self.set.bits();
        if let Space::Plus = self.space {
            bits &= !(1 << b' ' | 1 << b'+');
        }
        if let Percent::Keep = self.percent {
            bits |= 1 << b'%';
        }
        self.set.scan_class().with_bits(bits)
    }

    /// Encodes the UTF-8 text `text`, lazily.
    ///
    /// The result is [`Display`](core::fmt::Display), an iterator of string pieces, and converts with
    /// [`Encoded::into_cow`], which borrows `text` when nothing needs escaping.
    ///
    /// ```
    /// let segment = pct::rfc3986::SEGMENT.encoder();
    /// assert_eq!(segment.encode("a/b c").to_string(), "a%2Fb%20c");
    /// assert_eq!(
    ///     segment.encode("a/b c").collect::<Vec<_>>(),
    ///     ["a", "%2F", "b", "%20", "c"]
    /// );
    /// ```
    #[must_use]
    #[inline]
    pub const fn encode<'a>(&self, text: &'a str) -> Encoded<'a> {
        Encoded::text(text, *self)
    }

    /// Encodes the octets `bytes`, lazily. Bytes of `0x80` and above are always escaped, whatever the set's
    /// [`NonAscii`](crate::NonAscii) policy, since they are not characters on their own.
    ///
    /// ```
    /// let query = pct::rfc3986::QUERY.encoder();
    /// assert_eq!(
    ///     query.encode_bytes(b"\x12\xA0info").to_string(),
    ///     "%12%A0info"
    /// );
    /// ```
    #[must_use]
    #[inline]
    pub const fn encode_bytes<'a>(&self, bytes: &'a [u8]) -> Encoded<'a> {
        Encoded::octets(bytes, *self)
    }

    /// The exact length of `self.encode(text)` in bytes, or `usize::MAX` when it would not fit a `usize`.
    ///
    /// ```
    /// assert_eq!(
    ///     pct::whatwg::COMPONENT.encoded_len("a b€"),
    ///     "a%20b%E2%82%AC".len()
    /// );
    /// ```
    #[must_use]
    #[expect(
        clippy::inline_always,
        reason = "inlined with `Encoded::encoded_len`, so that a constant encoder stays a constant where it is called"
    )]
    #[inline(always)]
    pub fn encoded_len(&self, text: &str) -> usize {
        self.encode(text).encoded_len()
    }

    /// Writes `self.encode(text)` into `out` and returns its length.
    /// Bytes of `out` past that length may be overwritten as well, since the escaping kernels write whole chunks.
    ///
    /// ```
    /// let mut out = [0u8; 16];
    /// let len = pct::whatwg::COMPONENT.encode_to_slice("a b", &mut out)?;
    /// assert_eq!(&out[..len], b"a%20b");
    /// # Ok::<(), pct::BufferTooSmall>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`BufferTooSmall`] with the length needed when `out` is too short; what `out` then holds is unspecified.
    #[expect(
        clippy::inline_always,
        reason = "inlined with `Encoded::encode_to_slice`, so that a constant encoder stays a constant where it is called"
    )]
    #[inline(always)]
    pub fn encode_to_slice(&self, text: &str, out: &mut [u8]) -> Result<usize, BufferTooSmall> {
        self.encode(text).encode_to_slice(out)
    }

    /// Appends `self.encode(text)` to `out`.
    ///
    /// ```
    /// let mut url = String::from("/search/");
    /// pct::rfc3986::SEGMENT.encoder().encode_into("a/b", &mut url);
    /// assert_eq!(url, "/search/a%2Fb");
    /// ```
    #[cfg(feature = "alloc")]
    #[expect(
        clippy::inline_always,
        reason = "inlined with `Encoded::encode_into`, so that a constant encoder stays a constant where it is called"
    )]
    #[inline(always)]
    pub fn encode_into(&self, text: &str, out: &mut String) {
        self.encode(text).encode_into(out);
    }
}

#[cfg(test)]
#[cfg(feature = "alloc")]
mod tests {
    use crate::{BufferTooSmall, HexCase, NonAscii, Percent, Space, rfc3986};

    #[test]
    fn percent_policies_differ_on_stray_and_valid_escapes() {
        let encoder = rfc3986::UNRESERVED.encoder();
        assert_eq!(encoder.encode("%41%").to_string(), "%2541%25");
        assert_eq!(encoder.with_percent(Percent::KeepEscapes).encode("%41%4%zz%").to_string(), "%41%254%25zz%25");
        assert_eq!(encoder.with_percent(Percent::Keep).encode("%41%4 ").to_string(), "%41%4%20");
    }

    #[test]
    fn plus_for_space_escapes_a_literal_plus() {
        let encoder = rfc3986::UNRESERVED.add(b'+').add(b' ').encoder().with_space(Space::Plus);
        assert_eq!(encoder.encode("a b+c").to_string(), "a+b%2Bc");
    }

    #[test]
    fn non_ascii_text_follows_the_policy_and_octets_are_always_escaped() {
        let keep = rfc3986::UNRESERVED.with_non_ascii(NonAscii::Keep).encoder();
        assert_eq!(keep.encode("é ü").to_string(), "é%20ü");
        assert_eq!(keep.encode_bytes("é".as_bytes()).to_string(), "%C3%A9");
        let iri = rfc3986::UNRESERVED.with_non_ascii(NonAscii::Ucschar).encoder();
        assert_eq!(iri.encode("é\u{200E}\u{E000}x").to_string(), "é%E2%80%8E%EE%80%80x");
        assert_eq!(iri.with_hex_case(HexCase::Lower).encode("\u{85}").to_string(), "%c2%85");
    }

    #[test]
    fn lengths_and_slices_agree_with_the_display() {
        let segment = rfc3986::SEGMENT.encoder();
        for s in ["", "abc", "a b", "é/€", "%%%"] {
            let out = segment.encode(s).to_string();
            assert_eq!(segment.encoded_len(s), out.len());
            let mut buf = [0u8; 64];
            assert_eq!(segment.encode_to_slice(s, &mut buf), Ok(out.len()));
            assert_eq!(&buf[..out.len()], out.as_bytes());
            let mut encoded = String::from(">");
            segment.encode_into(s, &mut encoded);
            assert_eq!(encoded, format!(">{out}"));
        }
        let mut small = [0u8; 4];
        assert_eq!(segment.encode_to_slice("a b", &mut small), Err(BufferTooSmall::new(5)));
    }

    #[test]
    fn a_slice_gets_the_same_output_whatever_room_it_has_past_it() {
        // The kernels write into the slice itself from 56, 104, 152 and 200 bytes on, by the length of the input, and
        // through a buffer below.
        let encoders = [rfc3986::SEGMENT.encoder(), rfc3986::UNRESERVED.encoder().with_space(Space::Plus)];
        for encoder in encoders {
            for len in (1..64).step_by(if cfg!(miri) { 21 } else { 1 }) {
                for every in [1, 5, 30] {
                    let text: String = (0..len).map(|i| if i % every == 0 { ' ' } else { 'a' }).collect();
                    let expected = encoder.encode(&text).to_string();
                    for room in [55, 56, 57, 103, 104, 105, 151, 152, 153, 199, 200, 201] {
                        let mut out = vec![0u8; room];
                        let written = encoder.encode_to_slice(&text, &mut out);
                        if room < expected.len() {
                            assert_eq!(written, Err(BufferTooSmall::new(expected.len())), "{text:?} into {room}");
                        } else {
                            assert_eq!(written, Ok(expected.len()), "{text:?} into {room}");
                            assert_eq!(out.get(..expected.len()), Some(expected.as_bytes()), "{text:?} into {room}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_slice_of_the_exact_length_fits_and_one_byte_less_does_not() {
        let encoders = [rfc3986::SEGMENT.encoder(), rfc3986::UNRESERVED.add(b' ').encoder().with_space(Space::Plus)];
        let (lens, everies): (usize, &[usize]) = if cfg!(miri) { (24, &[1, 7]) } else { (140, &[1, 2, 3, 7, 50]) };
        for encoder in encoders {
            for len in 0..lens {
                for &every in everies {
                    let text: String = (0..len).map(|i| if i % every == 0 { ' ' } else { 'é' }).collect();
                    let expected = encoder.encode(&text).to_string();
                    let mut exact = vec![0u8; expected.len()];
                    assert_eq!(encoder.encode_to_slice(&text, &mut exact), Ok(expected.len()));
                    assert_eq!(exact, expected.as_bytes());
                    if let Some(short) = expected.len().checked_sub(1) {
                        let mut out = vec![0u8; short];
                        assert_eq!(encoder.encode_to_slice(&text, &mut out), Err(BufferTooSmall::new(expected.len())));
                    }
                }
            }
        }
    }
}
