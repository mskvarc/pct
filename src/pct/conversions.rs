//! Conversions between [`Pct`] or [`PctBuf`](crate::PctBuf) and the standard string and pointer types: every `From`,
//! `TryFrom`, `FromStr` and `ToOwned` of the two, and `Pct::into_cow_str`, the conversion the orphan rule keeps from
//! being a `From`.
//!
//! `Box<Pct>`, `Rc<Pct>` and `Arc<Pct>` are built from the `str` forms of the same pointers: `Pct` is a
//! `repr(transparent)` wrapper of `str`, so the allocation has the same layout and only the pointer type changes.

use crate::{Error, Pct};
#[cfg(feature = "alloc")]
use crate::{PctBuf, Rejected, pct::from_valid};
#[cfg(feature = "alloc")]
use alloc::{
    borrow::{Cow, ToOwned},
    boxed::Box,
    rc::Rc,
    string::String,
    sync::Arc,
};
#[cfg(feature = "alloc")]
use core::str::FromStr;

// The empty string is valid, so the default of `&str` is the default of `&Pct`; there is no field to derive from.
impl Default for &Pct {
    /// The empty string.
    fn default() -> Self {
        Pct::cast("")
    }
}

impl<'a> TryFrom<&'a str> for &'a Pct {
    type Error = Error;

    fn try_from(text: &'a str) -> Result<&'a Pct, Error> {
        Pct::new(text)
    }
}

impl<'a> TryFrom<&'a [u8]> for &'a Pct {
    type Error = Error;

    fn try_from(bytes: &'a [u8]) -> Result<&'a Pct, Error> {
        Pct::from_bytes(bytes)
    }
}

// `str` is `AsRef<str>`; a derive would only give `AsRef` of the field.
impl AsRef<Pct> for Pct {
    fn as_ref(&self) -> &Pct {
        self
    }
}

impl<'a> From<&'a Pct> for &'a str {
    fn from(pct: &'a Pct) -> &'a str {
        pct.as_str()
    }
}

#[cfg(feature = "alloc")]
impl ToOwned for Pct {
    type Owned = PctBuf;

    fn to_owned(&self) -> PctBuf {
        from_valid(String::from(self.as_str()))
    }
}

#[cfg(feature = "alloc")]
impl<'a> From<&'a Pct> for Cow<'a, Pct> {
    fn from(pct: &'a Pct) -> Cow<'a, Pct> {
        Cow::Borrowed(pct)
    }
}

/// `text`, a valid percent-encoded string, as a `Box<Pct>`.
#[cfg(feature = "alloc")]
pub(crate) fn box_from_valid(text: Box<str>) -> Box<Pct> {
    let raw = Box::into_raw(text) as *mut Pct;
    #[expect(unsafe_code, reason = "a `Box<str>` becomes a `Box<Pct>` of the same allocation")]
    // SAFETY: the pointer comes from `Box::<str>::into_raw`, and `Pct` is `repr(transparent)` over `str`, so the cast
    // keeps the length metadata and the allocation has the size and alignment a `Box<Pct>` frees with. The escape
    // invariant is the caller's and no `unsafe` relies on it.
    let pct = unsafe { Box::from_raw(raw) };
    pct
}

#[cfg(feature = "alloc")]
impl From<&Pct> for Box<Pct> {
    fn from(pct: &Pct) -> Box<Pct> {
        box_from_valid(Box::from(pct.as_str()))
    }
}

#[cfg(feature = "alloc")]
impl From<&Pct> for Rc<Pct> {
    fn from(pct: &Pct) -> Rc<Pct> {
        let raw = Rc::into_raw(Rc::<str>::from(pct.as_str())) as *const Pct;
        #[expect(unsafe_code, reason = "an `Rc<str>` becomes an `Rc<Pct>` of the same allocation")]
        // SAFETY: the pointer comes from `Rc::<str>::into_raw`, and `Pct` is `repr(transparent)` over `str`, so it has
        // the same size and alignment for the same length: the reference counts sit at the offset `Rc<Pct>` expects and
        // the allocation is freed with its own layout.
        let rc = unsafe { Rc::from_raw(raw) };
        rc
    }
}

#[cfg(feature = "alloc")]
impl From<&Pct> for Arc<Pct> {
    fn from(pct: &Pct) -> Arc<Pct> {
        let raw = Arc::into_raw(Arc::<str>::from(pct.as_str())) as *const Pct;
        #[expect(unsafe_code, reason = "an `Arc<str>` becomes an `Arc<Pct>` of the same allocation")]
        // SAFETY: the pointer comes from `Arc::<str>::into_raw`, and `Pct` is `repr(transparent)` over `str`, so it has
        // the same size and alignment for the same length: the reference counts sit at the offset `Arc<Pct>` expects and
        // the allocation is freed with its own layout.
        let arc = unsafe { Arc::from_raw(raw) };
        arc
    }
}

// Written by hand: no derive applies to a foreign pointer around a local unsized type.
#[cfg(feature = "alloc")]
impl Clone for Box<Pct> {
    fn clone(&self) -> Box<Pct> {
        Box::from(&**self)
    }
}

// Written by hand: no derive applies to a foreign pointer around a local unsized type.
#[cfg(feature = "alloc")]
impl Default for Box<Pct> {
    fn default() -> Box<Pct> {
        Box::from(<&Pct>::default())
    }
}

#[cfg(feature = "alloc")]
impl From<PctBuf> for String {
    fn from(buf: PctBuf) -> String {
        buf.into_string()
    }
}

#[cfg(feature = "alloc")]
impl FromStr for PctBuf {
    type Err = Error;

    #[cfg(feature = "alloc")]
    fn from_str(text: &str) -> Result<PctBuf, Error> {
        Pct::new(text).map(ToOwned::to_owned)
    }
}

#[cfg(feature = "alloc")]
impl TryFrom<String> for PctBuf {
    type Error = Rejected<String>;

    #[cfg(feature = "alloc")]
    fn try_from(text: String) -> Result<PctBuf, Rejected<String>> {
        PctBuf::from_string(text)
    }
}

#[cfg(feature = "alloc")]
impl From<&Pct> for PctBuf {
    fn from(pct: &Pct) -> PctBuf {
        pct.to_owned()
    }
}

#[cfg(feature = "alloc")]
impl From<Cow<'_, Pct>> for PctBuf {
    fn from(pct: Cow<'_, Pct>) -> PctBuf {
        pct.into_owned()
    }
}

#[cfg(feature = "alloc")]
impl From<PctBuf> for Cow<'_, Pct> {
    fn from(pct: PctBuf) -> Self {
        Cow::Owned(pct)
    }
}

#[cfg(feature = "alloc")]
impl Pct {
    /// The text of `pct`, borrowed when `pct` is and moved out of its `PctBuf` otherwise, so the `Cow<Pct>` of
    /// [`normalize`](Pct::normalize) or of an [`rfc3987`](crate::rfc3987) mapping becomes a `Cow<str>` without a copy.
    /// It is a function because the orphan rule refuses a `From` between two `Cow`s.
    ///
    /// ```
    /// use pct::Pct;
    /// use std::borrow::Cow;
    ///
    /// let decoded = Pct::into_cow_str(Pct::new("%7Euser")?.normalize());
    /// assert!(matches!(decoded, Cow::Owned(text) if text == "~user"));
    /// assert!(matches!(Pct::into_cow_str(Pct::new("~user")?.normalize()), Cow::Borrowed("~user")));
    /// # Ok::<(), pct::Error>(())
    /// ```
    #[must_use]
    pub fn into_cow_str(pct: Cow<'_, Pct>) -> Cow<'_, str> {
        match pct {
            Cow::Borrowed(pct) => Cow::Borrowed(pct.as_str()),
            Cow::Owned(buf) => Cow::Owned(buf.into_string()),
        }
    }
}

#[cfg(feature = "alloc")]
impl From<PctBuf> for Box<Pct> {
    fn from(pct: PctBuf) -> Box<Pct> {
        pct.into_boxed_pct()
    }
}

#[cfg(feature = "alloc")]
impl From<PctBuf> for Rc<Pct> {
    fn from(pct: PctBuf) -> Rc<Pct> {
        Rc::from(pct.as_pct())
    }
}

#[cfg(feature = "alloc")]
impl From<PctBuf> for Arc<Pct> {
    fn from(pct: PctBuf) -> Arc<Pct> {
        Arc::from(pct.as_pct())
    }
}

/// `boxed` as the `Box<str>` of the same allocation.
#[cfg(feature = "alloc")]
fn box_into_str(boxed: Box<Pct>) -> Box<str> {
    let raw = Box::into_raw(boxed) as *mut str;
    #[expect(unsafe_code, reason = "a `Box<Pct>` becomes a `Box<str>` of the same allocation")]
    // SAFETY: the pointer comes from `Box::<Pct>::into_raw`, and `Pct` is `repr(transparent)` over `str`, so the cast
    // keeps the length metadata and the allocation has the size and alignment a `Box<str>` frees with. A `str` asks
    // nothing more of its bytes than the `str` inside the `Pct` already holds.
    let text = unsafe { Box::from_raw(raw) };
    text
}

/// Takes the allocation of the box, as `String` does from a `Box<str>`.
#[cfg(feature = "alloc")]
impl From<Box<Pct>> for PctBuf {
    fn from(boxed: Box<Pct>) -> PctBuf {
        from_valid(String::from(box_into_str(boxed)))
    }
}

#[cfg(test)]
#[cfg(feature = "alloc")]
mod tests {
    use crate::{Pct, PctBuf, whatwg};
    use core::{cmp::Ordering, ptr};
    use std::{
        borrow::Cow,
        boxed::Box,
        rc::Rc,
        string::{String, ToString},
        sync::Arc,
    };

    #[test]
    fn pointers_keep_the_text() {
        let pct = Pct::new("a%20b").unwrap();
        assert_eq!(Box::<Pct>::from(pct).as_str(), "a%20b");
        let boxed = Box::<Pct>::from(pct);
        assert_eq!(boxed.clone(), boxed);
        assert_eq!(Rc::<Pct>::from(pct).as_str(), "a%20b");
        assert_eq!(Arc::<Pct>::from(pct).as_str(), "a%20b");
        assert_eq!(Cow::from(pct).into_owned(), PctBuf::from(pct));
        assert!(Box::<Pct>::default().is_empty() && <&Pct>::default().is_empty());
        assert_eq!(<&Pct>::try_from("%4").unwrap_err().index(), 0);
        let boxed = Box::<Pct>::from(pct);
        let address = boxed.as_str().as_ptr();
        let owned = PctBuf::from(boxed);
        assert_eq!((owned.as_str(), owned.as_str().as_ptr()), ("a%20b", address));
    }

    #[test]
    fn owned_strings_convert_keeping_the_text() {
        let buf = PctBuf::encode("a b", &whatwg::FORM);
        assert_eq!(buf.as_str(), "a+b");
        assert_eq!(Box::<Pct>::from(buf.clone()).as_str(), "a+b");
        assert_eq!(buf.clone().into_boxed_pct().as_str(), "a+b");
        assert_eq!(Rc::<Pct>::from(buf.clone()).as_str(), "a+b");
        assert_eq!(Arc::<Pct>::from(buf.clone()).as_str(), "a+b");
        assert_eq!(PctBuf::from(Cow::Borrowed(buf.as_pct())), buf);
        assert!(matches!(Cow::<Pct>::from(buf.clone()), Cow::Owned(_)));
        assert_eq!(String::from(buf.clone()), "a+b");
        assert_eq!(buf.to_string(), "a+b");
        assert!(buf == *buf.as_pct() && *buf.as_pct() == buf && buf == buf.as_pct() && buf.as_pct() == buf);
        let later = PctBuf::encode("b", &whatwg::FORM);
        assert!(buf < *later.as_pct() && *later.as_pct() > buf && buf < later.as_pct() && later.as_pct() > buf);
        assert_eq!(buf.partial_cmp(buf.as_pct()), Some(Ordering::Equal));
    }

    #[test]
    fn cows_of_pct_become_cows_of_str_without_a_copy() {
        let pct = Pct::new("a%20b").unwrap();
        let Cow::Borrowed(text) = Pct::into_cow_str(Cow::Borrowed(pct)) else {
            panic!("a borrowed `Pct` was copied");
        };
        assert!(ptr::eq(text, pct.as_str()));
        let buf = PctBuf::from(pct);
        let address = buf.as_str().as_ptr();
        let Cow::Owned(text) = Pct::into_cow_str(Cow::Owned(buf)) else {
            panic!("an owned `Pct` became borrowed");
        };
        assert_eq!((text.as_str(), text.as_ptr()), ("a%20b", address));
    }
}
