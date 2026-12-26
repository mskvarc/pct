//! Reading a form into a typed value with serde: [`from_str`] and [`from_bytes`] read a whole form, [`Deserializer`]
//! reads any sequence of pairs, and a [`Field`] is the deserializer of its own name or value.
//!
//! The pairs are those of [`parse`] and the text and octets those of the [`Field`], so a typed value and a loop over
//! the pairs never read the same bytes differently. A member that is a list takes the value of every pair that has
//! its name.

mod error;
mod field;
mod lists;
mod numbers;
#[cfg(test)]
mod tests;

pub use crate::form::serde::error::DeserializeError;
use crate::form::{Field, parse, serde::lists::Lists};
use core::iter;
use serde::{
    Deserialize,
    de::{
        self,
        DeserializeSeed,
        MapAccess,
        SeqAccess,
        Visitor,
        value::{MapDeserializer, SeqDeserializer},
    },
    forward_to_deserialize_any,
};

/// Reads the form `input` into a `T`, as [`Deserializer`] reads the pairs of [`parse`].
///
/// A struct takes each pair by its name, and a member reads its value as the [`Field`] describes: text decoded and
/// borrowed when nothing needed decoding, a number parsed after decoding, an `Option` that is `None` only when the name
/// is absent. A member that is a list, such as a `Vec`, takes the value of every pair that has its name.
///
/// ```
/// use pct::form;
/// use serde::Deserialize;
/// use std::borrow::Cow;
///
/// #[derive(Debug, PartialEq, Deserialize)]
/// struct Search<'a> {
///     #[serde(borrow)]
///     q: Cow<'a, str>,
///     #[serde(default)]
///     tag: Vec<String>,
///     page: Option<u32>,
///     sort: Option<Sort>,
/// }
///
/// #[derive(Debug, PartialEq, Deserialize)]
/// #[serde(rename_all = "lowercase")]
/// enum Sort {
///     Newest,
///     Oldest,
/// }
///
/// let search: Search<'_> =
///     form::from_str("q=rust+%26+simd&tag=fast&page=2&tag=no_std&sort=newest")?;
/// assert_eq!(
///     search,
///     Search {
///         q: "rust & simd".into(),
///         tag: vec!["fast".into(), "no_std".into()],
///         page: Some(2),
///         sort: Some(Sort::Newest)
///     }
/// );
///
/// let error = form::from_str::<Search<'_>>("q=x&page=two").unwrap_err();
/// assert_eq!(error.to_string(), "invalid digit found in string");
/// assert_eq!(error.name(), Some("page"));
/// # Ok::<(), form::DeserializeError>(())
/// ```
///
/// # Errors
///
/// A [`DeserializeError`] with the message of serde, of `T` or of the `FromStr` of a number, when the form does not
/// read as a `T`.
pub fn from_str<'de, T: Deserialize<'de>>(input: &'de str) -> Result<T, DeserializeError> {
    from_bytes(input.as_bytes())
}

/// Reads the form `input` into a `T`, as [`from_str`] does, from bytes that need not be UTF-8.
///
/// A name or a value that is not UTF-8 reads as text with U+FFFD, as the standard specifies, and as its octets into a
/// type that asks for bytes, such as `&[u8]`. A `Vec<u8>` is not one: serde reads it as a sequence of numbers.
///
/// ```
/// let pairs: Vec<(String, String)> = pct::form::from_bytes(b"a=1&b=caf%C3%A9+\xFF")?;
/// assert_eq!(
///     pairs,
///     [
///         ("a".into(), "1".into()),
///         ("b".into(), "café \u{FFFD}".into())
///     ]
/// );
/// # Ok::<(), pct::form::DeserializeError>(())
/// ```
///
/// # Errors
///
/// A [`DeserializeError`] with the message of serde, of `T` or of the `FromStr` of a number, when the form does not
/// read as a `T`.
pub fn from_bytes<'de, T: Deserialize<'de>>(input: &'de [u8]) -> Result<T, DeserializeError> {
    T::deserialize(Deserializer::new(parse(input)))
}

/// A serde deserializer of a form: of any sequence of name-value pairs, such as those of [`parse`].
///
/// The type that is read decides how the pairs are taken:
///
/// - A struct or a map takes each pair as an entry, in the order written.
/// - A sequence takes each pair as a tuple of a name and a value.
/// - `()` or a unit struct takes a form without pairs.
/// - A newtype struct passes its content through.
///
/// A name or a value is read by its [`Field`], which is a deserializer too. In a struct or a map, the type of a
/// member decides what a repeated name is:
///
/// - A member that asks for a sequence, such as a `Vec`, a set or a tuple, is a list. It takes the value of every
///   pair that has its name, in the order written, and the name is not an entry again. One pair makes a list of one
///   value. Without a pair the member is missing, as any other is, so a list that may be empty is an `Option` or has
///   `#[serde(default)]`.
/// - Any other member takes one value, and a repeated name is an entry once for each pair: a derived struct refuses
///   it as a duplicate field, and a map keeps the last value.
///
/// Two names are the same when their decoded text is. The type asks for a list, the form never does: a member that
/// takes whatever comes gets the text of one value, however often its name is written. A name such as `a[b]` is a
/// name like any other and does not make a nested value. So a list that a client writes under `tag[]` is that of a
/// member with `#[serde(rename = "tag[]")]`, and a member `tag` does not see it.
///
/// serde reads a `#[serde(flatten)]` group, and an enum that is untagged or internally tagged, before it knows the
/// types of the members, so each member there gets the text of one value. Text, a character and a unit variant read
/// from it. A number, a `bool` and a list do not, and the form does not guess that text is a number because it looks
/// like one. A group with such members reads as a value of its own from the same form, where the names it does not
/// know are skipped:
///
/// ```
/// use pct::form;
/// use serde::Deserialize;
///
/// #[derive(Debug, PartialEq, Deserialize)]
/// struct Page {
///     limit: u32,
/// }
///
/// #[derive(Debug, Deserialize)]
/// struct Search {
///     q: String,
///     #[serde(flatten)]
///     page: Page,
/// }
///
/// let query = "q=simd&limit=10";
/// let error = form::from_str::<Search>(query).unwrap_err();
/// assert_eq!(
///     error.to_string(),
///     "invalid type: string \"10\", expected u32"
/// );
/// assert_eq!(form::from_str::<Page>(query)?, Page { limit: 10 });
/// # Ok::<(), form::DeserializeError>(())
/// ```
///
/// [`from_str`] and [`from_bytes`] read a whole form. A caller that checks the pairs first, or reads only some of them,
/// gives the pairs themselves and writes no second form:
///
/// ```
/// use pct::form::{self, Deserializer};
/// use serde::Deserialize;
///
/// #[derive(Debug, PartialEq, Deserialize)]
/// #[serde(deny_unknown_fields)]
/// struct Page {
///     limit: Option<u32>,
///     offset: Option<u32>,
/// }
///
/// let pairs = form::parse("limit=10&q=a+b&offset=20");
/// let paging = pairs.filter(|(name, _)| name.decode_utf8_lossy() != "q");
/// assert_eq!(
///     Page::deserialize(Deserializer::new(paging))?,
///     Page {
///         limit: Some(10),
///         offset: Some(20)
///     }
/// );
/// # Ok::<(), form::DeserializeError>(())
/// ```
#[derive(Clone, Debug)]
pub struct Deserializer<I> {
    /// The pairs of the form, none of them read yet.
    pairs: I,
}

impl<'de, I: Iterator<Item = (Field<'de>, Field<'de>)>> Deserializer<I> {
    /// A deserializer of `pairs`, read in their order: an iterator of them or a collection, such as a `Vec`.
    ///
    /// The pairs are read once. When a member first asks for a list, those not yet read are collected, so that each
    /// list finds the later values of its name among them.
    #[must_use]
    pub fn new(pairs: impl IntoIterator<IntoIter = I>) -> Deserializer<I> {
        Deserializer { pairs: pairs.into_iter() }
    }
}

impl<'de, I: Iterator<Item = (Field<'de>, Field<'de>)>> de::Deserializer<'de> for Deserializer<I> {
    type Error = DeserializeError;

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option tuple tuple_struct
        map struct enum identifier ignored_any
    }

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeserializeError> {
        visitor.visit_map(Members {
            pairs: self.pairs,
            member: None,
            lists: None,
        })
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeserializeError> {
        visitor.visit_seq(Listed { pairs: self.pairs })
    }

    fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeserializeError> {
        MapDeserializer::new(self.pairs).end().and_then(|()| visitor.visit_unit())
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(self, _name: &'static str, visitor: V) -> Result<V::Value, DeserializeError> {
        self.deserialize_unit(visitor)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(self, _name: &'static str, visitor: V) -> Result<V::Value, DeserializeError> {
        visitor.visit_newtype_struct(self)
    }
}

/// The pairs of a form, for a type that reads it as a sequence: each pair as a sequence of its name and its value.
struct Listed<I> {
    /// The pairs not yet read.
    pairs: I,
}

impl<'de, I: Iterator<Item = (Field<'de>, Field<'de>)>> SeqAccess<'de> for Listed<I> {
    type Error = DeserializeError;

    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>, DeserializeError> {
        let Some((name, value)) = self.pairs.next() else {
            return Ok(None);
        };
        let pair = SeqDeserializer::new([name, value].into_iter());
        seed.deserialize(pair).map(Some).map_err(|error| error.with_name(name))
    }
}

/// The entries of a form, for a type that reads it as a struct or a map: each pair in the order written, except the
/// pairs that a list has taken.
struct Members<'de, I> {
    /// The pairs not yet read, until a member asks for a list, which moves them to `lists`.
    pairs: I,
    /// The pair whose name the type has read and whose value it has not.
    member: Option<(Field<'de>, Field<'de>)>,
    /// The pairs after the first list, from the moment a member asks for one.
    lists: Option<Lists<'de>>,
}

impl<'de, I: Iterator<Item = (Field<'de>, Field<'de>)>> MapAccess<'de> for Members<'de, I> {
    type Error = DeserializeError;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, DeserializeError> {
        self.member = match &mut self.lists {
            Some(lists) => lists.next_unread(),
            None => self.pairs.next(),
        };
        match self.member {
            Some((name, _)) => seed.deserialize(name).map(Some).map_err(|error| error.with_name(name)),
            None => Ok(None),
        }
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, DeserializeError> {
        match self.member.take() {
            Some((name, value)) => seed.deserialize(Member { name, value, members: self }).map_err(|error| error.with_name(name)),
            None => Err(de::Error::custom("a value was asked for before its name")),
        }
    }
}

/// The value of one entry of a form. It reads as its [`Field`] does, and where the type asks for a sequence it is
/// the list of its own value and of every later value of its name.
struct Member<'a, 'de, I> {
    /// The name of the entry.
    name: Field<'de>,
    /// The value of the entry.
    value: Field<'de>,
    /// The entries of the form, for the pairs that follow this one.
    members: &'a mut Members<'de, I>,
}

/// The methods of the `Member` deserializer that read one value, each as the [`Field`] reads it.
macro_rules! one_value {
    ($($method:ident)*) => {
        $(
            fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeserializeError> {
                self.value.$method(visitor)
            }
        )*
    };
}

impl<'de, I: Iterator<Item = (Field<'de>, Field<'de>)>> de::Deserializer<'de> for Member<'_, 'de, I> {
    type Error = DeserializeError;

    one_value! {
        deserialize_any deserialize_bool deserialize_i8 deserialize_i16 deserialize_i32 deserialize_i64 deserialize_i128
        deserialize_u8 deserialize_u16 deserialize_u32 deserialize_u64 deserialize_u128 deserialize_f32 deserialize_f64
        deserialize_char deserialize_str deserialize_string deserialize_bytes deserialize_byte_buf deserialize_unit
        deserialize_map deserialize_identifier deserialize_ignored_any
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(self, name: &'static str, visitor: V) -> Result<V::Value, DeserializeError> {
        self.value.deserialize_unit_struct(name, visitor)
    }

    fn deserialize_struct<V: Visitor<'de>>(self, name: &'static str, fields: &'static [&'static str], visitor: V) -> Result<V::Value, DeserializeError> {
        self.value.deserialize_struct(name, fields, visitor)
    }

    fn deserialize_enum<V: Visitor<'de>>(self, name: &'static str, variants: &'static [&'static str], visitor: V) -> Result<V::Value, DeserializeError> {
        self.value.deserialize_enum(name, variants, visitor)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeserializeError> {
        visitor.visit_some(self)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(self, _name: &'static str, visitor: V) -> Result<V::Value, DeserializeError> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeserializeError> {
        let Members { pairs, lists, .. } = self.members;
        let later = lists.get_or_insert_with(|| Lists::new(pairs)).take(self.name);
        SeqDeserializer::new(iter::once(self.value).chain(later)).deserialize_any(visitor)
    }

    fn deserialize_tuple<V: Visitor<'de>>(self, _len: usize, visitor: V) -> Result<V::Value, DeserializeError> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(self, _name: &'static str, _len: usize, visitor: V) -> Result<V::Value, DeserializeError> {
        self.deserialize_seq(visitor)
    }
}
