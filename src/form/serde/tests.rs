//! Typed reading of forms: every type a member can have, and every message.

use crate::form::{DeserializeError, Deserializer, Field, from_bytes, from_str, parse, serde::lists::SEARCHES};
use serde::{
    Deserialize,
    de::{self, DeserializeOwned, IgnoredAny, MapAccess, Visitor},
};
use std::{
    borrow::Cow,
    boxed::Box,
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fmt::{self, Debug, Display, Write},
    format,
    iter,
    str::FromStr,
    string::{String, ToString},
    vec,
    vec::Vec,
};

/// A choice of three, one of them under a name that a form writes with `+` or an escape.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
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

/// A query that refuses the names it does not know, with lists beside a member of one value.
#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Tagged {
    /// A list that may be empty.
    #[serde(default)]
    tag: Vec<String>,
    /// A list that may be absent, behind a newtype struct.
    id: Option<Ids>,
    /// One value.
    n: Option<u32>,
}

/// A list of numbers behind a newtype struct.
#[derive(Debug, PartialEq, Deserialize)]
struct Ids(Vec<u64>);

/// A query whose members are a set, a tuple and a tuple struct, which ask for a sequence as a `Vec` does.
#[derive(Debug, PartialEq, Deserialize)]
struct Shaped {
    /// A set of unit variants.
    size: BTreeSet<Size>,
    /// A tuple.
    point: (i32, i32),
    /// A tuple struct.
    span: Option<Span>,
}

/// A tuple struct of two numbers.
#[derive(Debug, PartialEq, Deserialize)]
struct Span(u8, u8);

/// A query with a list inside a flattened group, which serde hands its values as text.
#[derive(Debug, PartialEq, Deserialize)]
struct Flattened {
    /// A member of the query itself.
    n: Option<u32>,
    /// The group.
    #[serde(flatten)]
    tags: Tags,
}

/// The group of `Flattened`.
#[derive(Debug, PartialEq, Deserialize)]
struct Tags {
    /// The list.
    tag: Vec<String>,
}

/// A query with a flattened group that has a member of each kind that one value reads as.
#[derive(Debug, PartialEq, Deserialize)]
struct Mixed {
    /// A member of the query itself.
    n: Option<u32>,
    /// The group.
    #[serde(flatten)]
    kinds: Kinds,
}

/// The group of `Mixed`.
#[derive(Debug, Default, PartialEq, Deserialize)]
struct Kinds {
    /// Text.
    text: Option<String>,
    /// A character.
    letter: Option<char>,
    /// A unit variant.
    size: Option<Size>,
    /// A flag.
    exact: Option<bool>,
    /// A number.
    limit: Option<u32>,
    /// A floating-point number.
    ratio: Option<f64>,
}

/// An enum that serde reads from a buffer of the whole form, in which it finds the tag.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Figure {
    /// A variant whose member is text.
    Label {
        /// The text.
        text: String,
    },
    /// A variant whose member is a number.
    Square {
        /// The number.
        side: u32,
    },
}

/// An enum that serde reads from a buffer of the value, against each variant in turn.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    /// A list.
    Many(Vec<String>),
    /// One value.
    One(String),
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

/// Checks that the field `text` reads into a `T` as the `FromStr` of `T` reads its decoded text: to the same number
/// or with its message.
fn reads_as_parsed<T: DeserializeOwned + FromStr<Err: Display> + PartialEq + Debug>(text: &str) {
    let expected = Field::new(text).decode_utf8_lossy().parse::<T>().map_err(|error| error.to_string());
    let read = T::deserialize(Field::new(text)).map_err(|error| error.to_string());
    assert_eq!(read, expected, "{text:?}");
    // The same from a form, whose parser knows that the value has nothing to decode.
    let read = from_str::<Vec<(String, T)>>(&format!("n={text}")).map_err(|error| error.to_string());
    assert_eq!(read, expected.map(|number| vec![("n".into(), number)]), "{text:?}");
}

/// [`reads_as_parsed`] for every integer type.
fn reads_as_every_integer(text: &str) {
    reads_as_parsed::<u8>(text);
    reads_as_parsed::<u16>(text);
    reads_as_parsed::<u32>(text);
    reads_as_parsed::<u64>(text);
    reads_as_parsed::<u128>(text);
    reads_as_parsed::<i8>(text);
    reads_as_parsed::<i16>(text);
    reads_as_parsed::<i32>(text);
    reads_as_parsed::<i64>(text);
    reads_as_parsed::<i128>(text);
}

#[test]
fn integers_read_as_their_decoded_text_parses() {
    // Fewer of each under Miri, which runs every read some thousand times as long.
    let widths: &[u32] = if cfg!(miri) { &[8, 64] } else { &[8, 16, 32, 64, 128] };
    let lens: Vec<usize> = if cfg!(miri) { vec![0, 1, 8, 9, 19, 20] } else { (0..=23).collect() };
    let signs: &[&str] = if cfg!(miri) {
        &["", "-", "%2D"]
    } else {
        &["", "-", "+", "%2D", "%2B", " ", "--", "-+"]
    };
    let (others, places): (&[u8], usize) = if cfg!(miri) { (b":a", 7) } else { (b"/:-+ %aA.\0\x7F", 1) };
    // The ends of every type, and the numbers next to them.
    let mut ends = Vec::new();
    for &bits in widths {
        let unsigned = u128::MAX >> (128 - bits);
        let signed = i128::MAX >> (128 - bits);
        ends.extend([unsigned.to_string(), (unsigned - 1).to_string(), (unsigned / 10).to_string()]);
        ends.extend([signed.to_string(), (-signed).to_string(), format!("-{}", signed.unsigned_abs() + 1)]);
        if bits < 128 {
            ends.extend([(unsigned + 1).to_string(), (signed + 1).to_string(), format!("-{}", signed.unsigned_abs() + 2)]);
        }
    }
    for end in &ends {
        reads_as_every_integer(end);
        reads_as_every_integer(&format!("000{end}"));
    }
    // Every number of digits on both sides of what is read as words, with zeros in front, a sign and no digits.
    for len in lens {
        let counted: String = "1234567890".chars().cycle().take(len).collect();
        for number in [counted, "9".repeat(len), "0".repeat(len)] {
            for sign in signs {
                reads_as_every_integer(&format!("{sign}{number}"));
            }
        }
    }
    // Any byte that is no digit, at every place of a number that is read as words and of one that is not.
    for len in [3, 8, 16, 19] {
        for at in (0..len).step_by(places) {
            for &other in others {
                let mut number: Vec<u8> = b"1234567890".iter().copied().cycle().take(len).collect();
                number[at] = other;
                reads_as_every_integer(&String::from_utf8(number).unwrap());
            }
        }
    }
    reads_as_parsed::<bool>("true");
    reads_as_parsed::<bool>("false");
    for other in ["", "True", "1", "true ", "tru", "falsee", "%74rue", "t+rue"] {
        reads_as_parsed::<bool>(other);
    }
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
fn a_list_takes_every_value_of_its_name() {
    let tagged: Tagged = from_str("tag=a&n=1&tag=b+c&id=3&t%61g=&id=1&id=3").unwrap();
    assert_eq!(
        tagged,
        Tagged {
            tag: vec!["a".into(), "b c".into(), String::new()],
            id: Some(Ids(vec![3, 1, 3])),
            n: Some(1)
        }
    );
    // One pair is a list of one value, and no pair is no list.
    assert_eq!(from_str::<Tagged>("tag=").unwrap().tag, [""]);
    assert_eq!(from_str::<Tagged>("n=1&id=7").unwrap().id, Some(Ids(vec![7])));
    assert_eq!(
        from_str::<Tagged>("n=1").unwrap(),
        Tagged {
            n: Some(1),
            ..Tagged::default()
        }
    );
    assert_eq!(message::<Shaped>("point=1&point=2"), "missing field `size`");
    // A value of a list fails as it does alone, and a member of one value still refuses a second.
    assert_eq!(message::<Tagged>("id=3&tag=a&id=x"), "invalid digit found in string");
    assert_eq!(message::<Tagged>("n=1&tag=a&n=2&tag=b"), "duplicate field `n`");
    assert_eq!(
        message::<Tagged>("tag=a&bogus=1&tag=b"),
        "unknown field `bogus`, expected one of `tag`, `id`, `n`"
    );
}

#[test]
fn every_name_of_a_map_of_lists_is_a_list() {
    let lists: BTreeMap<String, Vec<u8>> = from_str("a=1&b=2&a=3&c=4&b=5&a=6").unwrap();
    assert_eq!(
        lists,
        BTreeMap::from([("a".into(), vec![1, 3, 6]), ("b".into(), vec![2, 5]), ("c".into(), vec![4])])
    );
    let lent: BTreeMap<&str, Vec<&str>> = from_str("a=x&b=y&a=z").unwrap();
    assert_eq!(lent, BTreeMap::from([("a", vec!["x", "z"]), ("b", vec!["y"])]));
    // Two names are one when their text is, which U+FFFD makes of any bytes that are not UTF-8.
    let replaced: BTreeMap<String, Vec<String>> = from_bytes(b"%FF=a&x=b&\xFE=c&%EF%BF%BD=d").unwrap();
    assert_eq!(
        replaced,
        BTreeMap::from([("\u{FFFD}".into(), vec!["a".into(), "c".into(), "d".into()]), ("x".into(), vec!["b".into()])])
    );
    assert_eq!(from_str::<BTreeMap<String, Vec<String>>>("&").unwrap(), BTreeMap::new());
}

/// The names that the forms of the tests below draw from, written in more ways than one: with an escape, a `+`,
/// bytes that are not UTF-8 and the text they are replaced by, what only looks like an escape, and names of one
/// length that differ after their first seven bytes alone.
const WRITTEN: [&[u8]; 24] = [
    b"a",
    b"%61",
    b"b",
    b"ab",
    b"a+b",
    b"a%20b",
    b"a b",
    b"\xFF",
    b"%FF",
    b"%EF%BF%BD",
    b"\xEF\xBF\xBD",
    b"\xC3\xA9",
    b"%C3%A9",
    b"%",
    b"%25",
    b"%zz",
    b"%2",
    b"",
    b"c",
    b"%63",
    b"prefix-one",
    b"prefix-two",
    b"prefix-%74wo",
    b"prefix+one",
];

/// A form of `pairs` pairs whose names are drawn from [`WRITTEN`] and from `more` names beside them, by `below`,
/// which gives a number below its bound.
fn form_of(pairs: usize, more: usize, mut below: impl FnMut(usize) -> usize) -> Vec<u8> {
    let mut form = Vec::new();
    for value in 0..pairs {
        match WRITTEN.get(below(WRITTEN.len() + more)) {
            Some(name) => form.extend_from_slice(name),
            None => form.extend_from_slice(format!("k{}", below(more)).as_bytes()),
        }
        form.extend_from_slice(format!("={value}&").as_bytes());
    }
    form
}

/// A source of numbers below a bound, the same in every run.
fn numbers() -> impl FnMut(usize) -> usize {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    move |bound| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % 4096).unwrap() % bound
    }
}

#[test]
fn a_map_of_many_lists_reads_as_the_pairs_group() {
    let mut below = numbers();
    let mut most = 0;
    for round in 0..if cfg!(miri) { 4 } else { 400 } {
        // Few names and many, so that some forms are searched alone and others are chained part of the way.
        let form = form_of(below(120), [0, 4, 30, 60][round % 4], &mut below);
        let mut lists = BTreeMap::<String, Vec<String>>::new();
        for (name, value) in parse(&form) {
            lists
                .entry(name.decode_utf8_lossy().into_owned())
                .or_default()
                .push(value.decode_utf8_lossy().into_owned());
        }
        assert_eq!(from_bytes(&form).as_ref(), Ok(&lists), "{}", form.escape_ascii());
        most = most.max(lists.len());
    }
    assert!(most > 2 * SEARCHES, "{most}");
}

#[test]
fn many_names_that_start_alike_are_told_apart_when_they_are_chained() {
    // More lists than are searched, whose names have one length and the same first seven bytes, in turns, plain and
    // with an escape, and names of which the text is the same but not the octets.
    let mut form = String::new();
    for value in 0..3 {
        for name in 0..4 * SEARCHES {
            let escape = if (name + value) % 3 == 0 { "%2D" } else { "-" };
            write!(form, "prefix{escape}{name:03}={value}&").unwrap();
        }
        form.push_str("%FF=0&%EF%BF%BD=1&a%FE=2&a%FF=3&");
    }
    let lists: BTreeMap<String, Vec<u8>> = from_str(&form).unwrap();
    assert_eq!(lists.len(), 4 * SEARCHES + 2);
    for (name, values) in lists {
        let expected: &[u8] = match name.as_str() {
            "\u{FFFD}" => &[0, 1, 0, 1, 0, 1],
            "a\u{FFFD}" => &[2, 3, 2, 3, 2, 3],
            _ => &[0, 1, 2],
        };
        assert_eq!(values, expected, "{name:?}");
    }
}

#[test]
fn short_names_are_told_apart_when_they_are_chained() {
    // Names of up to eight bytes that differ from others of their length in one byte, at every place, plain and with an
    // escape, and more of them than are searched.
    let names: Vec<String> = (1..=8)
        .flat_map(|len: usize| (0..=len).map(move |at| (0..len).map(|n| if n == at { 'b' } else { 'a' }).collect()))
        .collect();
    let mut form = String::new();
    for value in 0..3 {
        for (n, name) in names.iter().enumerate() {
            let name = if (n + value) % 3 == 0 { name.replacen('a', "%61", 1) } else { name.clone() };
            write!(form, "{name}={value}&").unwrap();
        }
    }
    let lists: BTreeMap<String, Vec<u8>> = from_str(&form).unwrap();
    assert_eq!(lists.len(), names.len());
    for name in names {
        assert_eq!(lists.get(&name).map(Vec::as_slice), Some(&[0, 1, 2][..]), "{name}");
    }
}

#[test]
fn names_that_start_alike_are_told_apart() {
    // Names of one length with the same first seven bytes, and names too long for their length to tell them apart.
    let (long, longer) = ("y".repeat(300), "y".repeat(301));
    let form = format!("{long}=1&{longer}=2&prefix-one=3&{long}=4&prefix-two=5&prefix-one=6&{longer}=7");
    let lists: BTreeMap<String, Vec<u8>> = from_str(&form).unwrap();
    assert_eq!(
        lists,
        BTreeMap::from([
            (long, vec![1, 4]),
            (longer, vec![2, 7]),
            ("prefix-one".into(), vec![3, 6]),
            ("prefix-two".into(), vec![5])
        ])
    );
}

/// What a member of [`Turns`] read: one value or a list.
#[derive(Debug, PartialEq)]
enum Read {
    /// One value.
    One(String),
    /// A list.
    Many(Vec<String>),
}

/// The entries of a form, read by a type that asks for a list at every third entry and for one value at the
/// others, whatever the name: the same name is then now one value and now a list.
#[derive(Debug, PartialEq)]
struct Turns(Vec<(String, Read)>);

impl<'de> Deserialize<'de> for Turns {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Turns, D::Error> {
        /// The visitor of [`Turns`].
        struct Entries;

        impl<'de> Visitor<'de> for Entries {
            type Value = Turns;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Turns, A::Error> {
                let mut entries = Vec::new();
                while let Some(name) = map.next_key::<String>()? {
                    let read = if entries.len() % 3 == 2 {
                        Read::Many(map.next_value()?)
                    } else {
                        Read::One(map.next_value()?)
                    };
                    entries.push((name, read));
                }
                Ok(Turns(entries))
            }
        }

        deserializer.deserialize_map(Entries)
    }
}

#[test]
fn a_list_takes_the_pairs_that_the_form_has_not_read() {
    let mut below = numbers();
    let (mut most, mut longest) = (0, 0);
    for round in 0..if cfg!(miri) { 4 } else { 400 } {
        let mut lists = 0;
        let form = form_of(below(150), [0, 4, 30, 60][round % 4], &mut below);
        // What the type must get: each pair in turn that no list took, and for a list every later pair of the
        // same name that no list took.
        let pairs: Vec<(String, String)> = parse(&form)
            .map(|(name, value)| (name.decode_utf8_lossy().into_owned(), value.decode_utf8_lossy().into_owned()))
            .collect();
        let mut taken = vec![false; pairs.len()];
        let mut expected = Vec::new();
        for (place, (name, value)) in pairs.iter().enumerate() {
            if taken[place] {
                continue;
            }
            if expected.len() % 3 == 2 {
                let mut values = vec![value.clone()];
                for (later, (other, value)) in pairs.iter().enumerate().skip(place + 1) {
                    if other == name && !taken[later] {
                        taken[later] = true;
                        values.push(value.clone());
                    }
                }
                longest = longest.max(values.len());
                lists += 1;
                expected.push((name.clone(), Read::Many(values)));
            } else {
                expected.push((name.clone(), Read::One(value.clone())));
            }
        }
        assert_eq!(from_bytes::<Turns>(&form), Ok(Turns(expected)), "{}", form.escape_ascii());
        most = most.max(lists);
    }
    // Some form has more lists than are searched, and some list more values than a few.
    assert!(most > SEARCHES && longest > 3, "{most} {longest}");
}

#[test]
fn a_set_and_a_tuple_are_lists() {
    let shaped: Shaped = from_str("size=large&point=1&span=7&size=small&point=-2&size=large&span=9").unwrap();
    assert_eq!(
        shaped,
        Shaped {
            size: BTreeSet::from([Size::Small, Size::Large]),
            point: (1, -2),
            span: Some(Span(7, 9))
        }
    );
    assert_eq!(message::<Shaped>("size=large&point=1"), "invalid length 1, expected a tuple of size 2");
    assert_eq!(
        message::<Shaped>("size=large&point=1&point=2&point=3"),
        "invalid length 3, expected 2 elements in sequence"
    );
    assert_eq!(
        message::<Shaped>("size=large&point=1&point=2&span=1"),
        "invalid length 1, expected tuple struct Span with 2 elements"
    );
    assert_eq!(
        message::<Shaped>("size=large&size=huge"),
        "unknown variant `huge`, expected one of `small`, `large`, `extra large`"
    );
}

#[test]
fn a_list_is_read_only_where_the_type_asks_for_one() {
    // A value of a list is one field, which is no list itself.
    assert_eq!(
        message::<BTreeMap<String, Vec<Vec<String>>>>("a=1&a=2"),
        "invalid type: string \"1\", expected a sequence"
    );
    // A flattened group gets the text of each pair, whether the name comes once or twice.
    assert_eq!(message::<Flattened>("n=1&tag=a"), "invalid type: string \"a\", expected a sequence");
    assert_eq!(message::<Flattened>("n=1&tag=a&tag=b"), "invalid type: string \"a\", expected a sequence");
    // A name that no member has is skipped each time it comes.
    assert_eq!(from_str::<Loose>("skipped=1&n=7&skipped=2").unwrap(), Loose { n: 7 });
    // A list reads from any pairs, which are read once: here from an iterator that cannot be cloned.
    let pairs: Vec<_> = parse("tag=a&q=x&tag=b&id=1").collect();
    let kept = pairs.iter().copied().filter(|(name, _)| name.decode_utf8_lossy() != "q");
    let once: Box<dyn Iterator<Item = (Field<'_>, Field<'_>)>> = Box::new(kept);
    assert_eq!(
        Tagged::deserialize(Deserializer::new(once)).unwrap(),
        Tagged {
            tag: vec!["a".into(), "b".into()],
            id: Some(Ids(vec![1])),
            n: None
        }
    );
    // Fields that were not parsed from a form do not say whether they need decoding.
    let built = [("t%61g", "a+b"), ("tag", "c"), ("t+g", "d"), ("tag", "%65")].map(|(name, value)| (Field::new(name), Field::new(value)));
    assert_eq!(
        Tagged::deserialize(Deserializer::new(iter::once((Field::new("n"), Field::new("7"))).chain(built)))
            .unwrap_err()
            .to_string(),
        "unknown field `t g`, expected one of `tag`, `id`, `n`"
    );
    let lists: BTreeMap<String, Vec<String>> = BTreeMap::deserialize(Deserializer::new(built)).unwrap();
    assert_eq!(
        lists,
        BTreeMap::from([("tag".into(), vec!["a b".into(), "c".into(), "e".into()]), ("t g".into(), vec!["d".into()])])
    );
}

#[test]
fn brackets_are_part_of_a_name() {
    /// A query whose list a client writes under a name with brackets.
    #[derive(Debug, PartialEq, Deserialize)]
    struct Bracketed {
        /// The list under that name.
        #[serde(rename = "id[]", default)]
        id: Vec<u8>,
        /// A list under a name without brackets.
        #[serde(default)]
        tag: Vec<String>,
    }

    let bracketed: Bracketed = from_str("id[]=1&tag[]=a&id%5B%5D=2").unwrap();
    assert_eq!(bracketed, Bracketed { id: vec![1, 2], tag: vec![] });
}

#[test]
fn a_member_that_serde_buffers_reads_as_text_alone() {
    assert_eq!(
        from_str::<Mixed>("n=1&text=10&letter=%C3%A9&size=extra+large").unwrap(),
        Mixed {
            n: Some(1),
            kinds: Kinds {
                text: Some("10".into()),
                letter: Some('é'),
                size: Some(Size::ExtraLarge),
                ..Kinds::default()
            }
        }
    );
    // What is parsed from the text of a value does not read from the buffer, which holds the text.
    assert_eq!(message::<Mixed>("limit=10"), "invalid type: string \"10\", expected u32");
    assert_eq!(message::<Mixed>("ratio=1.5"), "invalid type: string \"1.5\", expected f64");
    assert_eq!(message::<Mixed>("exact=true"), "invalid type: string \"true\", expected a boolean");
    // The group reads as a value of its own from the same form.
    assert_eq!(
        from_str::<Kinds>("n=1&limit=10&ratio=1.5&exact=true").unwrap(),
        Kinds {
            exact: Some(true),
            limit: Some(10),
            ratio: Some(1.5),
            ..Kinds::default()
        }
    );
    assert_eq!(from_str::<Figure>("kind=label&text=3").unwrap(), Figure::Label { text: "3".into() });
    assert_eq!(message::<Figure>("kind=square&side=3"), "invalid type: string \"3\", expected u32");
    // A member that takes whatever comes is one value, the last of its name in a map.
    let any: BTreeMap<String, OneOrMany> = from_str("a=1&a=2&b=3").unwrap();
    assert_eq!(
        any,
        BTreeMap::from([("a".into(), OneOrMany::One("2".into())), ("b".into(), OneOrMany::One("3".into()))])
    );
}

#[test]
fn a_value_asked_for_before_its_name_is_refused() {
    /// A visitor that breaks the rule of serde that the name of an entry is read before its value.
    struct Hasty;

    impl<'de> Visitor<'de> for Hasty {
        type Value = IgnoredAny;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a map")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<IgnoredAny, A::Error> {
            map.next_value()
        }
    }

    let error = de::Deserializer::deserialize_map(Deserializer::new(parse("a=1")), Hasty).unwrap_err();
    assert_eq!(error.to_string(), "a value was asked for before its name");
}

#[test]
fn a_member_of_one_value_gets_a_repeated_name_once_for_each_pair() {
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
    assert_eq!(name::<Tagged>("tag=a&id=1&n=2&id=x").as_deref(), Some("id"));
    assert_eq!(name::<Shaped>("size=large&point=1").as_deref(), Some("point"));
    // The pair whose name does not read.
    assert_eq!(name::<Query>("n=1&bog%75s=1").as_deref(), Some("bogus"));
    assert_eq!(name::<BTreeMap<u8, String>>("1=a&x=b").as_deref(), Some("x"));
    assert_eq!(name::<Vec<(u8, String)>>("1=a&x=b").as_deref(), Some("x"));
    // A member that is missing or comes twice.
    assert_eq!(name::<Loose>("a=1").as_deref(), Some("n"));
    assert_eq!(name::<Query>("n=1&q=a&n=2").as_deref(), Some("n"));
    // No one name: the form as a whole, a field alone, and a value from a buffer of serde, where a missing member still
    // has its name.
    assert_eq!(name::<()>("a=1"), None);
    assert_eq!(name::<String>("a=1"), None);
    assert_eq!(u8::deserialize(Field::new("x")).unwrap_err().name(), None);
    assert_eq!(name::<Mixed>("limit=10"), None);
    assert_eq!(name::<Figure>("kind=square").as_deref(), Some("side"));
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
