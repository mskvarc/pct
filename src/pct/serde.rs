//! `Serialize` and `Deserialize` for [`Pct`] and [`PctBuf`]: a string, checked when it is read.

use crate::Pct;
#[cfg(feature = "alloc")]
use crate::PctBuf;
#[cfg(feature = "alloc")]
use alloc::{boxed::Box, string::String};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

impl Serialize for Pct {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

/// Borrows the string from the input, so it needs a format and an input that lend strings: a string the format had to
/// unescape cannot be borrowed and is refused.
impl<'de: 'a, 'a> Deserialize<'de> for &'a Pct {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<&'a Pct, D::Error> {
        let text = <&'a str>::deserialize(deserializer)?;
        Pct::new(text).map_err(Error::custom)
    }
}

#[cfg(feature = "alloc")]
impl Serialize for PctBuf {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

#[cfg(feature = "alloc")]
impl<'de> Deserialize<'de> for PctBuf {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<PctBuf, D::Error> {
        let text = String::deserialize(deserializer)?;
        PctBuf::from_string(text).map_err(|error| Error::custom(error.error()))
    }
}

/// Through serde's `rc` feature, `Rc<Pct>` and `Arc<Pct>` deserialize as this does.
#[cfg(feature = "alloc")]
impl<'de> Deserialize<'de> for Box<Pct> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Box<Pct>, D::Error> {
        PctBuf::deserialize(deserializer).map(PctBuf::into_boxed_pct)
    }
}

#[cfg(test)]
mod tests {
    use crate::Pct;
    #[cfg(feature = "alloc")]
    use crate::PctBuf;
    #[cfg(feature = "alloc")]
    use std::{borrow::Cow, boxed::Box, rc::Rc, sync::Arc};
    use std::{string::ToString, vec::Vec};

    #[test]
    fn borrowed_strings_round_trip_and_are_checked_on_input() {
        let borrowed: Vec<&Pct> = serde_json::from_str(r#"["x%41", ""]"#).unwrap();
        assert_eq!(borrowed, [Pct::new("x%41").unwrap(), Pct::new("").unwrap()]);
        assert_eq!(serde_json::to_string(borrowed.first().unwrap()).unwrap(), r#""x%41""#);
        let error = serde_json::from_str::<&Pct>(r#""a%2""#).unwrap_err();
        assert!(error.to_string().starts_with("`%` not followed by two hex digits at byte 1"), "{error}");
        assert!(serde_json::from_str::<&Pct>(r#""%zz""#).is_err());
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn owned_strings_round_trip_and_are_checked_on_input() {
        let owned: PctBuf = serde_json::from_str(r#""a%20b""#).unwrap();
        assert_eq!(serde_json::to_string(&owned).unwrap(), r#""a%20b""#);
        let error = serde_json::from_str::<PctBuf>(r#""a%2""#).unwrap_err();
        assert!(error.to_string().starts_with("`%` not followed by two hex digits at byte 1"), "{error}");
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn every_owning_pointer_deserializes_and_checks() {
        let expected = Pct::new("a%20b").unwrap();
        assert_eq!(&*serde_json::from_str::<Box<Pct>>(r#""a%20b""#).unwrap(), expected);
        assert_eq!(&*serde_json::from_str::<Rc<Pct>>(r#""a%20b""#).unwrap(), expected);
        assert_eq!(&*serde_json::from_str::<Arc<Pct>>(r#""a%20b""#).unwrap(), expected);
        assert_eq!(&*serde_json::from_str::<Cow<'_, Pct>>(r#""a%20b""#).unwrap(), expected);
        assert!(serde_json::from_str::<Box<Pct>>(r#""%zz""#).is_err());
        assert!(serde_json::from_str::<Cow<'_, Pct>>(r#""%zz""#).is_err());
        assert_eq!(serde_json::to_string(&Box::<Pct>::from(expected)).unwrap(), r#""a%20b""#);
    }
}
