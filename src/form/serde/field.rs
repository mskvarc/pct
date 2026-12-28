//! A name or a value of a form as the deserializer of itself.

use crate::form::{
    Field,
    serde::{
        DeserializeError,
        numbers::{flag, parsed, signed, unsigned},
    },
};
use alloc::borrow::Cow;
use serde::{
    de::{self, IntoDeserializer, Visitor, value::CowStrDeserializer},
    forward_to_deserialize_any,
};

/// The methods of the [`Field`] deserializer that read a number or a `bool`, each by the function that reads its type
/// from a field.
macro_rules! numbers {
    ($($method:ident $visit:ident $read:ident,)*) => {
        $(
            fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeserializeError> {
                visitor.$visit($read(self)?)
            }
        )*
    };
}

/// One name or value of a form, read as the type asks:
///
/// - Text is [`decode_utf8_lossy`](Field::decode_utf8_lossy), borrowed from the form when nothing needed decoding, so
///   a `&str` and a borrowed `Cow<str>` take it without a copy. Text that needed decoding is owned: a `String` and a
///   `Cow<str>` take it, and a `&str` refuses it.
/// - Bytes are [`decode`](Field::decode): the octets themselves, where text has U+FFFD for the ones that are not
///   UTF-8. They are borrowed and owned as text is. A `&[u8]` asks for bytes, and so does a `Cow<[u8]>` under
///   `#[serde(borrow)]`. Without that attribute a `Cow<[u8]>` is what a `Vec<u8>` is to serde: a sequence of numbers.
/// - A number or a `bool` is parsed from the text by its `FromStr`, whose message is the error.
/// - An `Option` is `Some`, for an empty value too: only a name that is absent gives `None`.
/// - An enum is the unit variant that the text names.
/// - A newtype struct passes its content through.
/// - A value that the type ignores is not decoded.
///
/// ```
/// use pct::form::Field;
/// use serde::Deserialize;
///
/// assert_eq!(u16::deserialize(Field::new("8080"))?, 8080);
/// assert_eq!(<&str>::deserialize(Field::new("plain"))?, "plain");
/// assert!(<&str>::deserialize(Field::new("a+b")).is_err());
/// assert_eq!(String::deserialize(Field::new("a+b%2Bc"))?, "a b+c");
/// assert_eq!(Option::<bool>::deserialize(Field::new("true"))?, Some(true));
/// # Ok::<(), pct::form::DeserializeError>(())
/// ```
impl<'de> de::Deserializer<'de> for Field<'de> {
    type Error = DeserializeError;

    forward_to_deserialize_any! {
        char str string unit unit_struct seq tuple tuple_struct map struct identifier
    }

    numbers! {
        deserialize_bool visit_bool flag,
        deserialize_i8 visit_i8 signed,
        deserialize_i16 visit_i16 signed,
        deserialize_i32 visit_i32 signed,
        deserialize_i64 visit_i64 signed,
        deserialize_i128 visit_i128 signed,
        deserialize_u8 visit_u8 unsigned,
        deserialize_u16 visit_u16 unsigned,
        deserialize_u32 visit_u32 unsigned,
        deserialize_u64 visit_u64 unsigned,
        deserialize_u128 visit_u128 unsigned,
        deserialize_f32 visit_f32 parsed,
        deserialize_f64 visit_f64 parsed,
    }

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeserializeError> {
        // Most fields are text as they are written. The visitor gets that at once: a `Cow` that both kinds of field
        // share would go through memory, where reading it waits for the stores.
        if let Some(text) = self.written_text() {
            return visitor.visit_borrowed_str(text);
        }
        match self.decode_checked_lossy() {
            Cow::Borrowed(text) => visitor.visit_borrowed_str(text),
            Cow::Owned(text) => visitor.visit_string(text),
        }
    }

    fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeserializeError> {
        match self.decode() {
            Cow::Borrowed(octets) => visitor.visit_borrowed_bytes(octets),
            Cow::Owned(octets) => visitor.visit_byte_buf(octets),
        }
    }

    fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeserializeError> {
        self.deserialize_bytes(visitor)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeserializeError> {
        visitor.visit_some(self)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(self, _name: &'static str, visitor: V) -> Result<V::Value, DeserializeError> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(self, _name: &'static str, _variants: &'static [&'static str], visitor: V) -> Result<V::Value, DeserializeError> {
        visitor.visit_enum(CowStrDeserializer::new(self.decode_utf8_lossy()))
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeserializeError> {
        visitor.visit_unit()
    }
}

/// A [`Field`] is its own deserializer, so serde's map and sequence deserializers take the pairs of a form as they
/// are.
impl<'de> IntoDeserializer<'de, DeserializeError> for Field<'de> {
    type Deserializer = Field<'de>;

    fn into_deserializer(self) -> Field<'de> {
        self
    }
}
