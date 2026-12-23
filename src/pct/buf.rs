//! [`PctBuf`], the owned and growable [`Pct`].

use crate::{
    Encoder,
    Error,
    Pct,
    Percent,
    Rejected,
    Set,
    hex,
    pct::{PercentRule, check_literals, conversions::box_from_valid},
    scan,
};
use alloc::{boxed::Box, string::String, vec::Vec};
use core::{borrow::Borrow, cmp::Ordering, fmt, ops::Deref};

/// An owned percent-encoded string: a [`String`] in which every `%` starts an escape `%HH`. It dereferences to
/// [`Pct`].
///
/// ```
/// use pct::{Pct, PctBuf, pct, whatwg};
///
/// let mut query = PctBuf::new();
/// query.push_encoded("q", &whatwg::COMPONENT);
/// query.push_pct(pct!("="));
/// query.push_encoded("rust & simd", &whatwg::COMPONENT);
/// assert_eq!(query.as_str(), "q=rust%20%26%20simd");
/// assert_eq!(
///     query
///         .split_once(b'=')
///         .map(|(_, value)| value.decode_utf8_lossy().into_owned()),
///     Some("rust & simd".to_owned())
/// );
/// ```
#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PctBuf(String);

/// `text`, a valid percent-encoded string, as a `PctBuf`.
pub(crate) const fn from_valid(text: String) -> PctBuf {
    PctBuf(text)
}

impl PctBuf {
    /// An empty string.
    #[must_use]
    pub const fn new() -> PctBuf {
        PctBuf(String::new())
    }

    /// An empty string with room for `capacity` bytes.
    #[must_use]
    pub fn with_capacity(capacity: usize) -> PctBuf {
        PctBuf(String::with_capacity(capacity))
    }

    /// `text` as a `PctBuf`, if every `%` in it is followed by two hex digits.
    ///
    /// ```
    /// let buf = pct::PctBuf::from_string(String::from("a%20b"))?;
    /// assert_eq!(buf.as_str(), "a%20b");
    /// # Ok::<(), pct::Rejected<String>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Rejected`], which gives `text` back with the [`Error`] of [`Pct::new`].
    pub fn from_string(text: String) -> Result<PctBuf, Rejected<String>> {
        match Pct::new(&text) {
            Ok(_) => Ok(PctBuf(text)),
            Err(error) => Err(Rejected::new(text, error)),
        }
    }

    /// `text` as a `PctBuf`, if every `%` starts an escape and every other character is in `set`.
    ///
    /// ```
    /// use pct::{PctBuf, rfc3986};
    ///
    /// assert!(PctBuf::from_string_in(String::from("a%2Fb"), &rfc3986::SEGMENT).is_ok());
    /// let refused = PctBuf::from_string_in(String::from("a/b"), &rfc3986::SEGMENT)
    ///     .err()
    ///     .ok_or("accepted")?;
    /// assert_eq!(refused.error().index(), 1);
    /// # Ok::<(), &str>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Rejected`], which gives `text` back with the [`Error`] of [`Pct::new_in`].
    pub fn from_string_in(text: String, set: &Set) -> Result<PctBuf, Rejected<String>> {
        match Pct::new_in(&text, set) {
            Ok(_) => Ok(PctBuf(text)),
            Err(error) => Err(Rejected::new(text, error)),
        }
    }

    /// `text` encoded with `encoder`.
    ///
    /// A `%` that the encoder keeps must start an escape here, so [`Percent::Keep`] acts as [`Percent::KeepEscapes`]:
    /// a `%` followed by two hex digits is copied and any other becomes `%25`.
    ///
    /// ```
    /// use pct::{PctBuf, whatwg};
    ///
    /// assert_eq!(
    ///     PctBuf::encode("50% off", &whatwg::PATH).as_str(),
    ///     "50%25%20off"
    /// );
    /// ```
    #[must_use]
    #[expect(clippy::inline_always, reason = "inlined with `push_encoded`")]
    #[inline(always)]
    pub fn encode(text: &str, encoder: &Encoder) -> PctBuf {
        let mut pct = PctBuf::new();
        pct.push_encoded(text, encoder);
        pct
    }

    /// The string as a [`Pct`].
    #[must_use]
    pub const fn as_pct(&self) -> &Pct {
        Pct::cast(self.0.as_str())
    }

    /// The string, giving up the guarantee.
    #[must_use]
    pub fn into_string(self) -> String {
        self.0
    }

    /// The string as a `Box<Pct>`, without spare capacity.
    #[must_use]
    pub fn into_boxed_pct(self) -> Box<Pct> {
        box_from_valid(self.0.into_boxed_str())
    }

    /// The decoded octets, decoded in place in the string's own allocation.
    ///
    /// ```
    /// assert_eq!(
    ///     pct::PctBuf::from_string("a%20b".into())?.into_decoded(),
    ///     b"a b"
    /// );
    /// # Ok::<(), pct::Rejected<String>>(())
    /// ```
    #[must_use]
    pub fn into_decoded(self) -> Vec<u8> {
        let mut bytes = self.0.into_bytes();
        let mut read = 0;
        let mut written = 0;
        while let Some(found) = bytes.get(read..).and_then(scan::find_percent) {
            let percent = read + found;
            bytes.copy_within(read..percent, written);
            written += found;
            if let Some(&[_, hi, lo]) = bytes.get(percent..percent + 3)
                && let Some(slot) = bytes.get_mut(written)
            {
                *slot = hex::decode_valid(hi, lo);
            }
            written += 1;
            read = percent + 3;
        }
        let rest = bytes.len().saturating_sub(read);
        bytes.copy_within(read.., written);
        bytes.truncate(written + rest);
        bytes
    }

    /// Appends `text` encoded with `encoder`, with [`Percent::Keep`] acting as [`Percent::KeepEscapes`] as for
    /// [`encode`](PctBuf::encode).
    ///
    /// ```
    /// let mut buf = pct::PctBuf::new();
    /// buf.push_encoded("a b", &pct::rfc3986::SEGMENT.encoder());
    /// assert_eq!(buf.as_str(), "a%20b");
    /// ```
    #[expect(
        clippy::inline_always,
        reason = "inlined with `Encoder::encode_into`, so that a constant encoder stays a constant where it is called"
    )]
    #[inline(always)]
    pub fn push_encoded(&mut self, text: &str, encoder: &Encoder) {
        let encoder = match encoder.percent() {
            Percent::Keep => encoder.with_percent(Percent::KeepEscapes),
            Percent::Escape | Percent::KeepEscapes => *encoder,
        };
        encoder.encode_into(text, &mut self.0);
    }

    /// Appends `pct` as it is.
    ///
    /// ```
    /// let mut buf = pct::PctBuf::new();
    /// buf.push_pct(pct::pct!("%41"));
    /// assert_eq!(buf.as_str(), "%41");
    /// ```
    pub fn push_pct(&mut self, pct: &Pct) {
        self.0.push_str(pct.as_str());
    }

    /// Appends `text` as literal characters, which must all be in `set`.
    ///
    /// ```
    /// let mut buf = pct::PctBuf::new();
    /// buf.push_literal("a=b", &pct::rfc3986::QUERY)?;
    /// assert!(buf.push_literal("a b", &pct::rfc3986::QUERY).is_err());
    /// assert_eq!(buf.as_str(), "a=b");
    /// # Ok::<(), pct::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Disallowed`](crate::ErrorKind::Disallowed) at the first character outside `set`, a `%` included;
    /// nothing is appended then.
    pub fn push_literal(&mut self, text: &str, set: &Set) -> Result<(), Error> {
        check_literals(text, set, PercentRule::Refused)?;
        self.0.push_str(text);
        Ok(())
    }

    /// Reserves room for at least `additional` more bytes.
    pub fn reserve(&mut self, additional: usize) {
        self.0.reserve(additional);
    }

    /// The number of bytes the string holds without reallocating.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.0.capacity()
    }

    /// Empties the string, keeping its capacity.
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

// Written by hand: `Deref` derives forward to the field type, `String`, and a `PctBuf` dereferences to `Pct`.
impl Deref for PctBuf {
    type Target = Pct;

    fn deref(&self) -> &Pct {
        self.as_pct()
    }
}

// Written by hand: no derive gives `Borrow` of a type other than the field's.
impl Borrow<Pct> for PctBuf {
    fn borrow(&self) -> &Pct {
        self.as_pct()
    }
}

// Written by hand: no derive gives `Borrow` through a newtype. Sound because `Eq`, `Ord` and `Hash` are those of the
// encoded text, so a map keyed by `PctBuf` can be probed with a `&str`.
impl Borrow<str> for PctBuf {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl AsRef<Pct> for PctBuf {
    fn as_ref(&self) -> &Pct {
        self.as_pct()
    }
}

impl AsRef<str> for PctBuf {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl AsRef<[u8]> for PctBuf {
    fn as_ref(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

// A derive would show `PctBuf(..)` around the text.
impl fmt::Debug for PctBuf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl fmt::Display for PctBuf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl PartialEq<Pct> for PctBuf {
    fn eq(&self, other: &Pct) -> bool {
        self.as_pct() == other
    }
}

impl PartialEq<PctBuf> for Pct {
    fn eq(&self, other: &PctBuf) -> bool {
        self == other.as_pct()
    }
}

impl PartialEq<&Pct> for PctBuf {
    fn eq(&self, other: &&Pct) -> bool {
        self.as_pct() == *other
    }
}

impl PartialEq<PctBuf> for &Pct {
    fn eq(&self, other: &PctBuf) -> bool {
        *self == other.as_pct()
    }
}

// The order of the encoded text across the borrowed and the owned form, as `Path` and `PathBuf` have it.
impl PartialOrd<Pct> for PctBuf {
    fn partial_cmp(&self, other: &Pct) -> Option<Ordering> {
        self.as_pct().partial_cmp(other)
    }
}

impl PartialOrd<PctBuf> for Pct {
    fn partial_cmp(&self, other: &PctBuf) -> Option<Ordering> {
        self.partial_cmp(other.as_pct())
    }
}

impl PartialOrd<&Pct> for PctBuf {
    fn partial_cmp(&self, other: &&Pct) -> Option<Ordering> {
        self.as_pct().partial_cmp(*other)
    }
}

impl PartialOrd<PctBuf> for &Pct {
    fn partial_cmp(&self, other: &PctBuf) -> Option<Ordering> {
        (*self).partial_cmp(other.as_pct())
    }
}
