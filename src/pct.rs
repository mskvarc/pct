//! [`Pct`], the validated percent-encoded string slice, with its constructors, accessors and decoders.
//!
//! The invariant is one property of the text, so `Pct` is an unsized newtype over `str`: a `&str` becomes a `&Pct` at no
//! cost once checked, and `PctBuf`, `Cow` and smart pointers hold it the way they hold `str`.

#[cfg(feature = "alloc")]
mod buf;
mod conversions;
mod iter;
mod macros;
#[cfg(feature = "serde")]
mod serde;

#[cfg(feature = "alloc")]
pub use crate::pct::buf::PctBuf;
#[cfg(feature = "alloc")]
pub(crate) use crate::pct::buf::from_valid;
pub use crate::pct::iter::{DecodedBytes, Split};
#[cfg(feature = "alloc")]
use crate::utf8::{cow_str, cow_str_lossy};
use crate::{
    BufferTooSmall,
    Error,
    ErrorKind,
    Set,
    hex,
    scan::{self, NoRoom, Room, mode::Valid},
    utf8::char_at,
};
#[cfg(feature = "alloc")]
use alloc::borrow::Cow;
#[cfg(feature = "alloc")]
use core::str::Utf8Error;
use core::{
    fmt,
    ops::{Bound, RangeBounds},
    ptr,
    str,
};
use memchr::memchr_iter;

/// A percent-encoded string slice: text in which every `%` starts an escape `%HH`.
///
/// `Pct` is unsized, as `str` and `Path` are: it lives behind `&`, `Box`, `Rc`, `Arc` or `Cow`, and
/// [`PctBuf`](crate::PctBuf) owns one. An escape stands for any octet, so `%FF` is valid; decoding gives bytes, and
/// UTF-8 text is a checked view of them.
///
/// `==`, `Ord` and `Hash` compare the encoded text, as `str` does. The equivalences that depend on where the string is
/// used (RFC 3986 normalization, decoded octets, case-insensitive hosts) are methods: [`eq_normalized`](Pct::eq_normalized),
/// [`eq_decoded`](Pct::eq_decoded) and [`eq_normalized_with`](Pct::eq_normalized_with).
///
/// ```
/// use pct::Pct;
///
/// let s = Pct::new("caf%C3%A9%FF")?;
/// assert_eq!(&*s.decode(), b"caf\xC3\xA9\xFF");
/// assert!(s.decode_utf8().is_err());
/// assert_eq!(s.decode_utf8_lossy(), "café\u{FFFD}");
///
/// let a = Pct::new("%7euser")?;
/// let b = Pct::new("~user")?;
/// assert!(a != b && a.eq_normalized(b));
/// # Ok::<(), pct::Error>(())
/// ```
#[derive(PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct Pct(str);

impl Pct {
    /// `text` as a `Pct`, without a check; every caller has checked it.
    pub(crate) const fn cast(text: &str) -> &Pct {
        let raw = ptr::from_ref::<str>(text) as *const Pct;
        #[expect(unsafe_code, reason = "a `&str` becomes a `&Pct` of the same text")]
        // SAFETY: `Pct` is `repr(transparent)` over `str`, so the cast keeps the length metadata and the pointer has the
        // size, alignment and lifetime of `text`. The escape invariant is the caller's and no `unsafe` relies on it.
        let pct = unsafe { &*raw };
        pct
    }

    /// `text` as a `Pct`, if every `%` in it is followed by two hex digits. Which characters appear unescaped is not
    /// checked; [`new_in`](Pct::new_in) checks that too.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidEscape`] at the first `%` that starts no escape.
    ///
    /// ```
    /// use pct::Pct;
    ///
    /// assert!(Pct::new("a b%20c").is_ok());
    /// assert_eq!(Pct::new("%2").unwrap_err().index(), 0);
    /// ```
    #[inline]
    pub fn new(text: &str) -> Result<&Pct, Error> {
        scan::validate(text.as_bytes())?;
        Ok(Pct::cast(text))
    }

    /// `text` as a `Pct`, if every `%` starts an escape and every other character is in `set`.
    ///
    /// # Errors
    ///
    /// The first fault by position: [`ErrorKind::InvalidEscape`] or [`ErrorKind::Disallowed`].
    ///
    /// ```
    /// use pct::{ErrorKind, Pct, rfc3986};
    ///
    /// assert!(Pct::new_in("a%2Fb", &rfc3986::SEGMENT).is_ok());
    /// let error = Pct::new_in("a/b", &rfc3986::SEGMENT).unwrap_err();
    /// assert_eq!((error.kind(), error.index()), (ErrorKind::Disallowed, 1));
    /// ```
    #[inline]
    pub fn new_in<'a>(text: &'a str, set: &Set) -> Result<&'a Pct, Error> {
        let bytes = text.as_bytes();
        // Text of members alone, by far the most, is read once. A `%` is no member of any set.
        let first = if bytes.len() < 8 {
            // Fewer steps than a vector takes.
            bytes.iter().position(|&byte| !set.contains(byte)).unwrap_or(bytes.len())
        } else {
            scan::find_stop(bytes, &set.scan_class())
        };
        if first != bytes.len() {
            check_escaped(text, set, first)?;
        }
        Ok(Pct::cast(text))
    }

    /// `bytes` as a `Pct`, if they are UTF-8 and every `%` starts an escape.
    ///
    /// ```
    /// let pct = pct::Pct::from_bytes(b"a%20b")?;
    /// assert_eq!(pct.as_str(), "a%20b");
    /// assert!(pct::Pct::from_bytes(b"\xFF").is_err());
    /// # Ok::<(), pct::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidUtf8`] where the valid UTF-8 ends, which is checked first, or [`ErrorKind::InvalidEscape`].
    pub fn from_bytes(bytes: &[u8]) -> Result<&Pct, Error> {
        Pct::new(str::from_utf8(bytes).map_err(|error| Error::new(ErrorKind::InvalidUtf8, error.valid_up_to()))?)
    }

    /// `text` as a `Pct` in a `const`, if every `%` in it is followed by two hex digits. [`pct!`](crate::pct!) turns the
    /// `None` into a compile error.
    ///
    /// ```
    /// use pct::Pct;
    ///
    /// const PATH: Option<&Pct> = Pct::new_const("/caf%C3%A9");
    /// assert_eq!(PATH.map(Pct::as_str), Some("/caf%C3%A9"));
    /// assert_eq!(Pct::new_const("100%"), None);
    /// ```
    #[must_use]
    pub const fn new_const(text: &str) -> Option<&Pct> {
        let mut rest = text.as_bytes();
        loop {
            rest = match rest {
                [] => return Some(Pct::cast(text)),
                [b'%', hi, lo, tail @ ..] if hex::is_digit(*hi) && hex::is_digit(*lo) => tail,
                [b'%', ..] => return None,
                [_, tail @ ..] => tail,
            };
        }
    }

    /// The encoded text.
    #[must_use]
    pub const fn as_str(&self) -> &str {
        &self.0
    }

    /// The encoded text as bytes.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }

    /// The length of the encoded text in bytes, as for `str`.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the text is empty.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether the text holds an escape.
    ///
    /// ```
    /// assert!(pct::Pct::new("a%20b")?.has_escapes());
    /// assert!(!pct::Pct::new("a-b")?.has_escapes());
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub fn has_escapes(&self) -> bool {
        scan::find_percent(self.as_bytes()).is_some()
    }

    /// The number of escapes.
    ///
    /// ```
    /// assert_eq!(pct::Pct::new("caf%C3%A9%20")?.escape_count(), 3);
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub fn escape_count(&self) -> usize {
        // A count per 32 bytes fits a byte, so the compiler sums byte lanes and widens once per chunk.
        let (chunks, tail) = self.as_bytes().as_chunks::<32>();
        let percents = |bytes: &[u8]| bytes.iter().map(|&byte| u8::from(byte == b'%')).fold(0u8, u8::wrapping_add);
        chunks.iter().map(|chunk| usize::from(percents(chunk))).sum::<usize>() + usize::from(percents(tail))
    }

    /// The exact length of the decoded octets: two bytes fewer per escape.
    ///
    /// ```
    /// assert_eq!(pct::Pct::new("a%20b")?.decoded_len(), 3);
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub fn decoded_len(&self) -> usize {
        self.len() - 2 * self.escape_count()
    }

    /// The decoded octets, lazily, from either end.
    ///
    /// ```
    /// let s = pct::Pct::new("a%2Fb")?;
    /// assert!(s.decoded_bytes().eq(*b"a/b"));
    /// assert!(s.decoded_bytes().rev().eq(*b"b/a"));
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub const fn decoded_bytes(&self) -> DecodedBytes<'_> {
        DecodedBytes::new(self.as_bytes())
    }

    /// The parts between unescaped occurrences of `delimiter`. An escaped delimiter does not split, and neither does a
    /// hex digit inside an escape. `%` never splits, since every `%` starts an escape, and neither does a byte of `0x80`
    /// or above, which would cut a character in two.
    ///
    /// ```
    /// let s = pct::Pct::new("a/b%2Fc//%41")?;
    /// let parts: Vec<&str> = s.split(b'/').map(|part| part.as_str()).collect();
    /// assert_eq!(parts, ["a", "b%2Fc", "", "%41"]);
    /// assert_eq!(s.split(b'4').count(), 1);
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub const fn split(&self, delimiter: u8) -> Split<'_> {
        Split::new(self, delimiter)
    }

    /// The parts before and after the first unescaped `delimiter`.
    ///
    /// ```
    /// let s = pct::Pct::new("k%3D=v=w")?;
    /// let (key, value) = s.split_once(b'=').unwrap();
    /// assert_eq!((key.as_str(), value.as_str()), ("k%3D", "v=w"));
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub fn split_once(&self, delimiter: u8) -> Option<(&Pct, &Pct)> {
        let at = self.find_literal(delimiter)?;
        Some((Pct::cast(self.0.get(..at)?), Pct::cast(self.0.get(at + 1..)?)))
    }

    /// The position of the first unescaped `delimiter`.
    fn find_literal(&self, delimiter: u8) -> Option<usize> {
        if delimiter == b'%' || !delimiter.is_ascii() {
            return None;
        }
        memchr_iter(delimiter, self.as_bytes()).find(|&at| self.is_boundary(at))
    }

    /// Whether position `at` is outside every escape.
    fn is_boundary(&self, at: usize) -> bool {
        let percent_at = |back: usize| at.checked_sub(back).and_then(|i| self.as_bytes().get(i)) == Some(&b'%');
        !percent_at(1) && !percent_at(2)
    }

    /// The part in `range`, if both ends fall on character boundaries outside every escape.
    ///
    /// ```
    /// let s = pct::Pct::new("a%20b")?;
    /// assert_eq!(s.get(1..4).map(|part| part.as_str()), Some("%20"));
    /// assert_eq!(s.get(2..), None);
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub fn get(&self, range: impl RangeBounds<usize>) -> Option<&Pct> {
        let start = match range.start_bound() {
            Bound::Included(&start) => start,
            Bound::Excluded(&start) => start.checked_add(1)?,
            Bound::Unbounded => 0,
        };
        let end = match range.end_bound() {
            Bound::Included(&end) => end.checked_add(1)?,
            Bound::Excluded(&end) => end,
            Bound::Unbounded => self.len(),
        };
        let part = self.0.get(start..end)?;
        (self.is_boundary(start) && self.is_boundary(end)).then(|| Pct::cast(part))
    }

    /// Decodes into `out` and returns the decoded length.
    ///
    /// ```
    /// let mut out = [0u8; 8];
    /// let len = pct::Pct::new("caf%C3%A9")?.decode_to_slice(&mut out)?;
    /// assert_eq!(&out[..len], "café".as_bytes());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`BufferTooSmall`] when `out` is shorter than [`decoded_len`](Pct::decoded_len); what `out` then holds is
    /// unspecified.
    pub fn decode_to_slice(&self, out: &mut [u8]) -> Result<usize, BufferTooSmall> {
        // Escapes that were validated have no fault, so the slice being short is all that can go wrong.
        match scan::decode_into::<Valid, true>(self.as_bytes(), Room::of(out)) {
            Ok(Ok(len)) => Ok(len),
            Ok(Err(_)) | Err(NoRoom) => Err(BufferTooSmall::new(self.decoded_len())),
        }
    }

    /// The decoded octets, borrowed when there is no escape.
    ///
    /// ```
    /// use std::borrow::Cow;
    ///
    /// assert_eq!(&*pct::Pct::new("%FF%41")?.decode(), b"\xFFA");
    /// assert!(matches!(
    ///     pct::Pct::new("plain")?.decode(),
    ///     Cow::Borrowed(b"plain")
    /// ));
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[cfg(feature = "alloc")]
    #[must_use]
    #[inline]
    pub fn decode(&self) -> Cow<'_, [u8]> {
        scan::decode::<Valid>(self.as_bytes())
    }

    /// The decoded octets as UTF-8 text, checked strictly (no overlong form, no surrogate).
    ///
    /// ```
    /// assert_eq!(pct::Pct::new("caf%C3%A9")?.decode_utf8()?, "café");
    /// assert!(pct::Pct::new("%C0%AF")?.decode_utf8().is_err());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The `Utf8Error` of the decoded octets.
    #[cfg(feature = "alloc")]
    #[inline]
    pub fn decode_utf8(&self) -> Result<Cow<'_, str>, Utf8Error> {
        match self.decode() {
            Cow::Owned(decoded) => cow_str(Cow::Owned(decoded)),
            Cow::Borrowed(_) => Ok(Cow::Borrowed(self.as_str())),
        }
    }

    /// The decoded octets as text, each invalid UTF-8 sequence replaced by U+FFFD.
    ///
    /// ```
    /// assert_eq!(pct::Pct::new("a%FFb")?.decode_utf8_lossy(), "a\u{FFFD}b");
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[cfg(feature = "alloc")]
    #[must_use]
    pub fn decode_utf8_lossy(&self) -> Cow<'_, str> {
        match self.decode() {
            Cow::Owned(decoded) => cow_str_lossy(Cow::Owned(decoded)),
            Cow::Borrowed(_) => Cow::Borrowed(self.as_str()),
        }
    }
}

/// Checks that every `%` of `text` starts an escape and every other character is in `set`, for text whose first byte
/// that is no ASCII member lies at `first`.
///
/// Mostly the rest is checked in one pass, and escapes next to each other cost no more than members do. Where that does
/// not settle it, the members and the escapes are checked apart, and the fault that comes first counts.
#[inline(never)]
fn check_escaped(text: &str, set: &Set, first: usize) -> Result<(), Error> {
    let bytes = text.as_bytes();
    let class = set.scan_class();
    let rest = bytes.get(first..).unwrap_or_default();
    if rest.first() == Some(&b'%') && scan::members(rest, &class) {
        return Ok(());
    }
    let class = class.with_byte(b'%');
    let mut at = first;
    let disallowed = loop {
        at += scan::find_stop_any(bytes.get(at..).unwrap_or_default(), &class);
        if at == bytes.len() {
            break None;
        }
        // A set may lack hex digits, which are no members where they stand in an escape.
        if let Some(start) = (at.saturating_sub(2)..at).find(|&start| hex::escape_at(bytes, start).is_some()) {
            at = start + 3;
        } else if let Some(len) = member_len(bytes, at, set) {
            at += len;
        } else {
            break Some(at);
        }
    };
    match (scan::validate(bytes), disallowed) {
        (Err(error), Some(at)) if error.index() > at => Err(Error::new(ErrorKind::Disallowed, at)),
        (Ok(()), Some(at)) => Err(Error::new(ErrorKind::Disallowed, at)),
        (escapes, _) => escapes,
    }
}

/// Checks that every character of `text` is in `set`, for text that is taken as it is and so holds no escape.
#[cfg(feature = "alloc")]
fn check_literals(text: &str, set: &Set) -> Result<(), Error> {
    let bytes = text.as_bytes();
    let class = set.scan_class();
    let mut at = 0;
    loop {
        at += scan::find_stop(bytes.get(at..).unwrap_or_default(), &class);
        if at == bytes.len() {
            return Ok(());
        }
        at += member_len(bytes, at, set).ok_or(Error::new(ErrorKind::Disallowed, at))?;
    }
}

/// The length of the non-ASCII character at `at`, if `set` decides about such characters one at a time and has it.
fn member_len(bytes: &[u8], at: usize, set: &Set) -> Option<usize> {
    let c = char_at(bytes, at)?;
    (!c.is_ascii() && set.decides_per_char() && set.contains_char(c)).then(|| c.len_utf8())
}

// A derive would show `Pct(..)` around the text.
impl fmt::Debug for Pct {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl fmt::Display for Pct {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl AsRef<str> for Pct {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl AsRef<[u8]> for Pct {
    fn as_ref(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

#[cfg(test)]
#[cfg(feature = "alloc")]
mod tests;
