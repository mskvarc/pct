//! The equivalences of percent-encoded strings that depend on where they are used: RFC 3986 normalization, any other
//! [`Normalizer`], and equal decoded octets.
//!
//! `Eq` on [`Pct`] is identity of the encoded text, the one equivalence that is right in every context. Every coarser
//! one is right in some contexts and wrong in others (`a%2Fb` and `a/b` are one path segment and two), so the caller
//! picks it here.

mod chunked_hasher;
mod keys;
pub(crate) mod normalizer;

pub use crate::equivalence::{
    keys::{DecodedKey, NormalizedKey},
    normalizer::{AsciiCase, NormalizedBytes, Normalizer},
};
use crate::{Pct, equivalence::chunked_hasher::ChunkedHasher};
#[cfg(feature = "alloc")]
use crate::{
    equivalence::normalizer::{Piece, Pieces},
    pct::from_valid,
};
#[cfg(feature = "alloc")]
use alloc::{borrow::Cow, string::String};
use core::{cmp::Ordering, hash::Hasher};

impl Pct {
    /// The bytes of the RFC 3986 normal form, lazily.
    ///
    /// ```
    /// let pct = pct::Pct::new("%7euser/%2f")?;
    /// assert_eq!(pct.normalized_bytes().collect::<Vec<u8>>(), b"~user/%2F");
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub const fn normalized_bytes(&self) -> NormalizedBytes<'_> {
        self.normalized_bytes_with(&Normalizer::RFC3986)
    }

    /// The bytes of the normal form under `normalizer`, lazily.
    ///
    /// ```
    /// use pct::{AsciiCase, Normalizer, Pct};
    ///
    /// let host = Normalizer::RFC3986.with_ascii_case(AsciiCase::Lower);
    /// assert_eq!(
    ///     Pct::new("Ex%41mple")?
    ///         .normalized_bytes_with(&host)
    ///         .collect::<Vec<u8>>(),
    ///     b"example"
    /// );
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub const fn normalized_bytes_with(&self, normalizer: &Normalizer) -> NormalizedBytes<'_> {
        NormalizedBytes::new(self.as_str(), *normalizer)
    }

    /// Whether the string is in RFC 3986 normal form.
    ///
    /// ```
    /// use pct::Pct;
    ///
    /// assert!(Pct::new("~user/%2F")?.is_normalized());
    /// assert!(!Pct::new("%7Euser")?.is_normalized());
    /// assert!(!Pct::new("a%2f")?.is_normalized());
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub fn is_normalized(&self) -> bool {
        self.is_normalized_with(&Normalizer::RFC3986)
    }

    /// Whether the string is in the normal form of `normalizer`.
    ///
    /// ```
    /// use pct::{AsciiCase, Normalizer, Pct};
    ///
    /// let host = Normalizer::RFC3986.with_ascii_case(AsciiCase::Lower);
    /// let pct = Pct::new("Example.com")?;
    /// assert!(pct.is_normalized() && !pct.is_normalized_with(&host));
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub fn is_normalized_with(&self, normalizer: &Normalizer) -> bool {
        match normalizer.ascii_case() {
            AsciiCase::Preserve => normalizer.escapes_are_normal(self.as_bytes()),
            AsciiCase::Lower => {
                (!self.as_bytes().iter().any(u8::is_ascii_uppercase) && !self.has_escapes())
                    || self.normalized_bytes_with(normalizer).eq(self.as_bytes().iter().copied())
            }
        }
    }

    /// The RFC 3986 normal form (section 6.2.2.1 and 6.2.2.2): escapes of `unreserved` decoded, every other escape in
    /// upper-case hex. Borrowed when the string is already normal.
    ///
    /// ```
    /// let pct = pct::Pct::new("%7euser/%2f")?;
    /// assert_eq!(pct.normalize().as_str(), "~user/%2F");
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[cfg(feature = "alloc")]
    #[must_use]
    pub fn normalize(&self) -> Cow<'_, Pct> {
        self.normalize_with(&Normalizer::RFC3986)
    }

    /// The normal form under `normalizer`, borrowed when the string is already normal.
    ///
    /// ```
    /// use pct::{AsciiCase, Normalizer, Pct};
    /// use std::borrow::Cow;
    ///
    /// let host = Normalizer::RFC3986.with_ascii_case(AsciiCase::Lower);
    /// assert_eq!(
    ///     Pct::new("EXAMPLE%2ecom")?.normalize_with(&host).as_str(),
    ///     "example.com"
    /// );
    /// assert!(matches!(
    ///     Pct::new("example.com")?.normalize_with(&host),
    ///     Cow::Borrowed(_)
    /// ));
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[cfg(feature = "alloc")]
    #[must_use]
    pub fn normalize_with(&self, normalizer: &Normalizer) -> Cow<'_, Pct> {
        if self.is_normalized_with(normalizer) {
            return Cow::Borrowed(self);
        }
        let mut out = String::with_capacity(self.len());
        for piece in Pieces::<false>::new(self.as_str(), *normalizer) {
            match piece {
                Piece::Literal(text) => normalizer.push_cased(&mut out, text),
                Piece::Encoded(escape) => out.extend(escape.iter().copied().map(char::from)),
                Piece::Decoded(c) => out.push(c),
            }
        }
        Cow::Owned(from_valid(out))
    }

    /// Whether both strings have the same RFC 3986 normal form.
    ///
    /// ```
    /// let (a, b) = (
    ///     pct::Pct::new("%7Euser/%c3%a9")?,
    ///     pct::Pct::new("~user/%C3%A9")?,
    /// );
    /// assert!(a != b && a.eq_normalized(b));
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub fn eq_normalized(&self, other: &Pct) -> bool {
        self.eq_normalized_with(other, &Normalizer::RFC3986)
    }

    /// The order of the RFC 3986 normal forms.
    ///
    /// ```
    /// use std::cmp::Ordering;
    ///
    /// let (z, b) = (pct::Pct::new("%7A")?, pct::Pct::new("b")?);
    /// assert_eq!(z.cmp_normalized(b), Ordering::Greater);
    /// assert_eq!(z.as_str().cmp(b.as_str()), Ordering::Less);
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub fn cmp_normalized(&self, other: &Pct) -> Ordering {
        self.cmp_normalized_with(other, &Normalizer::RFC3986)
    }

    /// Hashes the RFC 3986 normal form, so that strings equal under [`eq_normalized`](Pct::eq_normalized) hash alike.
    ///
    /// ```
    /// use std::hash::{DefaultHasher, Hasher};
    ///
    /// let hash = |text| -> Result<u64, pct::Error> {
    ///     let mut hasher = DefaultHasher::new();
    ///     pct::Pct::new(text)?.hash_normalized(&mut hasher);
    ///     Ok(hasher.finish())
    /// };
    /// assert_eq!(hash("%7Euser")?, hash("~user")?);
    /// # Ok::<(), pct::Error>(())
    /// ```
    pub fn hash_normalized<H: Hasher>(&self, state: &mut H) {
        self.hash_normalized_with(&Normalizer::RFC3986, state);
    }

    /// Whether both strings have the same normal form under `normalizer`.
    ///
    /// ```
    /// use pct::{AsciiCase, Normalizer, Pct};
    ///
    /// let host = Normalizer::RFC3986.with_ascii_case(AsciiCase::Lower);
    /// let (a, b) = (Pct::new("Example.COM")?, Pct::new("example.com")?);
    /// assert!(!a.eq_normalized(b) && a.eq_normalized_with(b, &host));
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub fn eq_normalized_with(&self, other: &Pct, normalizer: &Normalizer) -> bool {
        match normalizer.ascii_case() {
            AsciiCase::Preserve if !self.has_escapes() && !other.has_escapes() => self == other,
            AsciiCase::Preserve | AsciiCase::Lower => self.normalized_bytes_with(normalizer).eq(other.normalized_bytes_with(normalizer)),
        }
    }

    /// The order of the normal forms under `normalizer`.
    ///
    /// ```
    /// use pct::{AsciiCase, Normalizer, Pct};
    /// use std::cmp::Ordering;
    ///
    /// let host = Normalizer::RFC3986.with_ascii_case(AsciiCase::Lower);
    /// let (b, a) = (Pct::new("B.example")?, Pct::new("a.example")?);
    /// assert_eq!(b.cmp_normalized(a), Ordering::Less);
    /// assert_eq!(b.cmp_normalized_with(a, &host), Ordering::Greater);
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub fn cmp_normalized_with(&self, other: &Pct, normalizer: &Normalizer) -> Ordering {
        self.normalized_bytes_with(normalizer).cmp(other.normalized_bytes_with(normalizer))
    }

    /// Hashes the normal form under `normalizer`.
    ///
    /// ```
    /// use pct::{AsciiCase, Normalizer, Pct};
    /// use std::hash::{DefaultHasher, Hasher};
    ///
    /// let host = Normalizer::RFC3986.with_ascii_case(AsciiCase::Lower);
    /// let hash = |text| -> Result<u64, pct::Error> {
    ///     let mut hasher = DefaultHasher::new();
    ///     Pct::new(text)?.hash_normalized_with(&host, &mut hasher);
    ///     Ok(hasher.finish())
    /// };
    /// assert_eq!(hash("Ex%41mple.COM")?, hash("example.com")?);
    /// # Ok::<(), pct::Error>(())
    /// ```
    pub fn hash_normalized_with<H: Hasher>(&self, normalizer: &Normalizer, state: &mut H) {
        let mut hasher = ChunkedHasher::text(state);
        hasher.extend(self.normalized_bytes_with(normalizer));
        hasher.finish();
    }

    /// Whether both strings decode to the same octets.
    ///
    /// ```
    /// let (a, b) = (pct::Pct::new("a%2Fb")?, pct::Pct::new("a/b")?);
    /// assert!(a != b && a.eq_decoded(b));
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub fn eq_decoded(&self, other: &Pct) -> bool {
        if self.has_escapes() || other.has_escapes() {
            self.decoded_bytes().eq(other.decoded_bytes())
        } else {
            self == other
        }
    }

    /// The order of the decoded octets.
    ///
    /// ```
    /// use std::cmp::Ordering;
    ///
    /// let (z, a) = (pct::Pct::new("%7A")?, pct::Pct::new("a")?);
    /// assert_eq!(z.cmp_decoded(a), Ordering::Greater);
    /// assert_eq!(z.as_str().cmp(a.as_str()), Ordering::Less);
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub fn cmp_decoded(&self, other: &Pct) -> Ordering {
        self.decoded_bytes().cmp(other.decoded_bytes())
    }

    /// Hashes the decoded octets, so that strings equal under [`eq_decoded`](Pct::eq_decoded) hash alike. The octets
    /// come after their length, as a `[u8]` hashes, since an octet may be `0xFF`: strings hashed in a row hash alike only
    /// when each pair decodes alike.
    ///
    /// ```
    /// use std::hash::{DefaultHasher, Hasher};
    ///
    /// let hash = |texts: &[&str]| -> Result<u64, pct::Error> {
    ///     let mut hasher = DefaultHasher::new();
    ///     for text in texts {
    ///         pct::Pct::new(text)?.hash_decoded(&mut hasher);
    ///     }
    ///     Ok(hasher.finish())
    /// };
    /// assert_eq!(hash(&["a%2Fb"])?, hash(&["a/b"])?);
    /// assert_ne!(hash(&["x", "%FF"])?, hash(&["x%FF", ""])?);
    /// # Ok::<(), pct::Error>(())
    /// ```
    pub fn hash_decoded<H: Hasher>(&self, state: &mut H) {
        let escapes = self.escape_count();
        let mut hasher = ChunkedHasher::octets(state, self.len() - 2 * escapes);
        if escapes == 0 {
            hasher.write(self.as_bytes());
        } else {
            hasher.extend(self.decoded_bytes());
        }
        hasher.finish();
    }
}

#[cfg(test)]
#[cfg(feature = "alloc")]
mod tests;
