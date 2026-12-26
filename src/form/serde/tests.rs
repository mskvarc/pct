//! Typed reading of forms: every type a member can have, and every message.

use crate::form::{DeserializeError, Deserializer, Field, from_bytes, from_str, parse};
use serde::{
    Deserialize,
    de::{self, IgnoredAny},
};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    error::Error,
    fmt::Debug,
    format,
    string::{String, ToString},
    vec::Vec,
};

/// A choice of three, one of them under a name that a form writes with `+` or an escape.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Size {
    /// Read from `small`.
    Small,
    /// Read from `large`.
    Large,
    /// Read from `extra large`.
    #[serde(rename = "extra large")]
    ExtraLarge,
}

/// A query that refuses the names it does not know, with a member of each kind that is parsed.
#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    /// A flag.
    exact: Option<bool>,
    /// A number.
    n: Option<u32>,
    /// A unit variant.
    size: Option<Size>,
    /// Text behind a newtype struct.
    q: Option<Name>,
}

/// Text behind a newtype struct.
#[derive(Debug, PartialEq, Deserialize)]
struct Name(String);

/// Members that borrow from the form when nothing needs decoding.
#[derive(Debug, PartialEq, Deserialize)]
struct Lent<'a> {
    /// Text that is lent or owned.
    #[serde(borrow, default)]
    q: Cow<'a, str>,
    /// Text that must be lent.
    #[serde(default)]
    r: &'a str,
    /// Octets that are lent or owned.
    #[serde(borrow, default)]
    v: Cow<'a, [u8]>,
}

/// A query that skips the names it does not know, with a flattened group, which serde buffers before it reads.
#[derive(Debug, PartialEq, Deserialize)]
struct Grouped {
    /// A member of the query itself.
    q: Option<String>,
    /// The members of the group.
    #[serde(flatten)]
    page: Page,
}

/// The group of `Grouped`.
#[derive(Debug, PartialEq, Deserialize)]
struct Page {
    /// The first member of the group.
    limit: Option<String>,
    /// The second member of the group.
    offset: Option<String>,
}

/// A query that skips the names it does not know.
#[derive(Debug, PartialEq, Deserialize)]
struct Loose {
    /// The one member that is read.
    n: u8,
}

/// A unit struct, for a form that must have no pairs.
#[derive(Debug, PartialEq, Deserialize)]
struct Empty;

/// A newtype struct around a whole form.
#[derive(Debug, PartialEq, Deserialize)]
struct Whole(BTreeMap<String, String>);

/// An enum with a variant of each kind that is not a unit.
#[derive(Debug, PartialEq, Deserialize)]
enum Shape {
    /// A newtype variant.
    Newtype(u8),
    /// A tuple variant.
    Tuple(u8, u8),
    /// A struct variant.
    Struct {
        /// Its one member.
        side: u8,
    },
}

/// The message of the error with which `input` does not read as a `T`.
fn message<'de, T: Deserialize<'de> + Debug>(input: &'de str) -> String {
    from_str::<T>(input).unwrap_err().to_string()
}

#[test]
fn numbers_and_flags_parse_after_decoding() {
    assert_eq!(
        from_str::<Query>("n=3&exact=true").unwrap(),
        Query {
            exact: Some(true),
            n: Some(3),
            ..Query::default()
        }
    );
    // `+` is a space, which no number has, and `%2B` is the sign.
    assert_eq!(message::<Query>("n=+3"), "invalid digit found in string");
    assert_eq!(from_str::<Query>("n=%2B3").unwrap().n, Some(3));
    assert_eq!(message::<Query>("n=99999999999"), "number too large to fit in target type");
    assert_eq!(message::<Query>("n=-1"), "invalid digit found in string");
    assert_eq!(message::<Query>("exact=yes"), "provided string was not `true` or `false`");
    let wide: Vec<(String, u128)> = from_str("a=340282366920938463463374607431768211455").unwrap();
    assert_eq!(wide, [("a".into(), u128::MAX)]);
    let signed: Vec<(String, i128)> = from_str("a=-170141183460469231731687303715884105728").unwrap();
    assert_eq!(signed, [("a".into(), i128::MIN)]);
    let floats: Vec<(String, f64)> = from_str("a=1e3&b=-0.5").unwrap();
    assert_eq!(floats, [("a".into(), 1000.0), ("b".into(), -0.5)]);
    let chars: Vec<(char, char)> = from_str("a=%C3%A9").unwrap();
    assert_eq!(chars, [('a', 'é')]);
}

#[test]
fn an_option_is_some_whenever_the_name_is_there() {
    assert_eq!(from_str::<Query>("").unwrap(), Query::default());
    assert_eq!(from_str::<Query>("q").unwrap().q, Some(Name(String::new())));
    assert_eq!(from_str::<Query>("q=").unwrap().q, Some(Name(String::new())));
    assert_eq!(message::<Query>("exact="), "provided string was not `true` or `false`");
    assert_eq!(message::<Query>("n="), "cannot parse integer from empty string");
}

#[test]
fn text_and_octets_are_lent_when_nothing_decodes() {
    let lent: Lent<'_> = from_str("q=plain&r=lent&v=raw%zz").unwrap();
    assert!(matches!(lent.q, Cow::Borrowed("plain")));
    assert_eq!(lent.r, "lent");
    assert!(matches!(lent.v, Cow::Borrowed(b"raw%zz")));
    let owned: Lent<'_> = from_str("q=a+b&v=%FF").unwrap();
    assert!(matches!(owned.q, Cow::Owned(ref text) if text == "a b"));
    assert!(matches!(owned.v, Cow::Owned(ref octets) if octets == b"\xFF"));
    assert_eq!(message::<Lent<'_>>("r=a+b"), "invalid type: string \"a b\", expected a borrowed string");
}

#[test]
fn invalid_utf8_is_replaced_in_text_and_kept_in_octets() {
    let text: Vec<(String, String)> = from_bytes(b"v=%FF&\xFF=a").unwrap();
    assert_eq!(text, [("v".into(), "\u{FFFD}".into()), ("\u{FFFD}".into(), "a".into())]);
    let octets: Lent<'_> = from_bytes(b"v=a\xFF%FE").unwrap();
    assert_eq!(&*octets.v, b"a\xFF\xFE");
    let raw: Lent<'_> = from_bytes(b"v=a\xFF").unwrap();
    assert!(matches!(raw.v, Cow::Borrowed(b"a\xFF")));
    assert_eq!(from_str::<Lent<'_>>("q=%zz%&v=%zz%").unwrap().q, "%zz%");
    // A `Vec<u8>` asks for numbers and not for octets.
    assert_eq!(message::<Vec<(String, Vec<u8>)>>("v=abc"), "invalid type: string \"abc\", expected a sequence");
}

#[test]
fn enums_read_unit_variants_by_their_decoded_name() {
    assert_eq!(from_str::<Query>("size=small").unwrap().size, Some(Size::Small));
    assert_eq!(from_str::<Query>("size=%6Carge").unwrap().size, Some(Size::Large));
    assert_eq!(from_str::<Query>("size=extra+large").unwrap().size, Some(Size::ExtraLarge));
    assert_eq!(from_str::<Query>("size=extra%20large").unwrap().size, Some(Size::ExtraLarge));
    assert_eq!(
        message::<Query>("size=huge"),
        "unknown variant `huge`, expected one of `small`, `large`, `extra large`"
    );
    assert_eq!(
        message::<Vec<(String, Shape)>>("s=Newtype"),
        "invalid type: unit variant, expected newtype variant"
    );
    assert_eq!(message::<Vec<(String, Shape)>>("s=Tuple"), "invalid type: unit variant, expected tuple variant");
    assert_eq!(
        message::<Vec<(String, Shape)>>("s=Struct"),
        "invalid type: unit variant, expected struct variant"
    );
}

#[test]
fn a_repeated_name_reaches_the_type_once_for_each_pair() {
    assert_eq!(message::<Query>("n=1&n=2"), "duplicate field `n`");
    assert_eq!(message::<Query>("n=1&%6E=2"), "duplicate field `n`");
    let pairs: Vec<(String, String)> = from_str("a=1&&a=2&").unwrap();
    assert_eq!(pairs, [("a".into(), "1".into()), ("a".into(), "2".into())]);
    let map: BTreeMap<String, String> = from_str("a=1&b=x&a=2").unwrap();
    assert_eq!(map, BTreeMap::from([("a".into(), "2".into()), ("b".into(), "x".into())]));
}

#[test]
fn unknown_names_are_refused_or_skipped() {
    assert_eq!(message::<Query>("bogus=1"), "unknown field `bogus`, expected one of `exact`, `n`, `size`, `q`");
    assert_eq!(message::<Query>("=1"), "unknown field ``, expected one of `exact`, `n`, `size`, `q`");
    let grouped: Grouped = from_str("bogus=%FF+x&limit=3&q=a%26b&offset=6").unwrap();
    assert_eq!(
        grouped,
        Grouped {
            q: Some("a&b".into()),
            page: Page {
                limit: Some("3".into()),
                offset: Some("6".into())
            }
        }
    );
    assert_eq!(message::<Grouped>("limit=1&limit=2"), "duplicate field `limit`");
    assert_eq!(from_str::<Loose>("skipped=%FF+%zz&n=7&also").unwrap(), Loose { n: 7 });
    assert_eq!(message::<Loose>("skipped=1"), "missing field `n`");
    from_str::<IgnoredAny>("a=1&b").unwrap();
}

#[test]
fn a_form_reads_as_a_unit_or_through_a_newtype() {
    from_str::<()>("").unwrap();
    from_str::<()>("&&").unwrap();
    assert_eq!(message::<()>("a=1"), "invalid length 1, expected 0 elements in map");
    assert_eq!(message::<()>("a&b"), "invalid length 2, expected 0 elements in map");
    assert_eq!(from_str::<Empty>("&").unwrap(), Empty);
    assert_eq!(message::<Empty>("a=1"), "invalid length 1, expected 0 elements in map");
    assert_eq!(from_str::<Whole>("a=1").unwrap(), Whole(BTreeMap::from([("a".into(), "1".into())])));
    assert_eq!(message::<String>("a=1"), "invalid type: map, expected a string");
    assert_eq!(message::<Vec<(String, Vec<String>)>>("a=1"), "invalid type: string \"1\", expected a sequence");
    assert_eq!(message::<Vec<(String, ())>>("a="), "invalid type: string \"\", expected unit");
}

#[test]
fn any_sequence_of_pairs_reads() {
    let pairs: Vec<_> = parse("n=1&exact=yes&q=x").collect();
    let one = pairs.iter().copied().filter(|(name, _)| name.decode_utf8_lossy() == "n");
    assert_eq!(Query::deserialize(Deserializer::new(one)).unwrap().n, Some(1));
    let rest = pairs.iter().copied().filter(|(name, _)| name.decode_utf8_lossy() != "n");
    let error = Query::deserialize(Deserializer::new(rest)).unwrap_err();
    assert_eq!(error.to_string(), "provided string was not `true` or `false`");
    // A collection reads as an iterator does.
    let built = [(Field::new("q"), Field::new("a+b"))];
    assert_eq!(Query::deserialize(Deserializer::new(built)).unwrap().q, Some(Name("a b".into())));
    assert_eq!(
        Query::deserialize(Deserializer::new(pairs)).unwrap_err().to_string(),
        "provided string was not `true` or `false`"
    );
    let deserializer = Deserializer::new(parse("a=1"));
    assert_eq!(
        BTreeMap::<String, u8>::deserialize(deserializer.clone()).unwrap(),
        BTreeMap::from([("a".into(), 1)])
    );
    assert!(format!("{deserializer:?}").contains(r#"Pairs { rest: "a=1" }"#));
}

#[test]
fn a_field_reads_alone() {
    assert_eq!(u32::deserialize(Field::new("7")).unwrap(), 7);
    assert_eq!(<&str>::deserialize(Field::new("plain")).unwrap(), "plain");
    assert_eq!(String::deserialize(Field::new("50%25+off")).unwrap(), "50% off");
    assert_eq!(Option::<Size>::deserialize(Field::new("large")).unwrap(), Some(Size::Large));
    assert_eq!(Name::deserialize(Field::new("a+b")).unwrap(), Name("a b".into()));
    assert_eq!(<&[u8]>::deserialize(Field::new(b"\xFFraw")).unwrap(), b"\xFFraw");
    assert_eq!(
        bool::deserialize(Field::new("1")).unwrap_err().to_string(),
        "provided string was not `true` or `false`"
    );
}

#[test]
fn an_error_has_the_name_it_is_about() {
    /// The name of the error with which `input` does not read as a `T`.
    fn name<'de, T: Deserialize<'de> + Debug>(input: &'de str) -> Option<String> {
        from_str::<T>(input).unwrap_err().name().map(Into::into)
    }

    // The pair whose value does not read, wherever it stands and however its name is written.
    assert_eq!(name::<Query>("q=a&n=two&exact=true").as_deref(), Some("n"));
    assert_eq!(name::<Query>("%6E=two").as_deref(), Some("n"));
    assert_eq!(name::<Query>("size=huge").as_deref(), Some("size"));
    assert_eq!(name::<Vec<(String, u8)>>("a=1&b=x&c=2").as_deref(), Some("b"));
    // The pair whose name does not read.
    assert_eq!(name::<Query>("n=1&bog%75s=1").as_deref(), Some("bogus"));
    assert_eq!(name::<BTreeMap<u8, String>>("1=a&x=b").as_deref(), Some("x"));
    assert_eq!(name::<Vec<(u8, String)>>("1=a&x=b").as_deref(), Some("x"));
    // A member that is missing or comes twice.
    assert_eq!(name::<Loose>("a=1").as_deref(), Some("n"));
    assert_eq!(name::<Query>("n=1&q=a&n=2").as_deref(), Some("n"));
    // No one name: the form as a whole, a field alone.
    assert_eq!(name::<()>("a=1"), None);
    assert_eq!(name::<String>("a=1"), None);
    assert_eq!(u8::deserialize(Field::new("x")).unwrap_err().name(), None);
}

#[test]
fn an_error_is_its_message_and_its_name() {
    /// Accepts the types an error must be for a caller that boxes it, sends it or builds one of its own.
    fn usable<T: Error + de::Error + Send + Sync + 'static>() {}
    usable::<DeserializeError>();
    let error = from_str::<Query>("n=x").unwrap_err();
    assert_eq!(error.to_string(), "invalid digit found in string");
    assert_eq!(error, from_str::<Query>("q=1&n=1x").unwrap_err());
    assert_ne!(error, from_str::<Vec<(String, u8)>>("m=x").unwrap_err());
    assert_ne!(error, from_str::<Query>("n=").unwrap_err());
    assert_ne!(error, <DeserializeError as de::Error>::custom("invalid digit found in string"));
    assert_eq!(
        format!("{error:?}"),
        r#"DeserializeError { message: "invalid digit found in string", name: Some("n") }"#
    );
}
