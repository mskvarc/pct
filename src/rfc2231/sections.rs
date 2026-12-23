//! The encoding of a parameter value, split into sections when it is long.

use crate::{
    BufferTooSmall,
    encoder::{Composite, Output},
    http::ATTR_CHAR,
    rfc2231::{ATTRIBUTE_CHAR, keeps_plain_value},
    rfc8187::{EncodedValue, Language, VALUE},
};
use core::{
    error,
    fmt::{self, Display},
    iter::FusedIterator,
};

/// Encodes the parameter `attribute` with the value `value` in UTF-8 and the language `language`: one
/// `attribute*=UTF-8'language'…` when the encoded value takes at most `max_section` bytes, and sections
/// `attribute*0*=UTF-8'language'…; attribute*1*=…` otherwise.
///
/// Each section holds at most `max_section` bytes of encoded value, the `UTF-8'language'` of section 0 aside, and at
/// least one character. Sections split only between characters, never inside an escape or a UTF-8 sequence. An
/// [`Assembler`](crate::rfc2231::Assembler) with the default [`Limits`](crate::rfc2231::Limits) takes 64 sections of
/// one attribute, so `max_section` wants to be large enough for the longest value.
///
/// ```
/// let sections = pct::rfc2231::encode("title", "€ rates", None, 9)?;
/// assert_eq!(
///     sections.to_string(),
///     "title*0*=UTF-8''%E2%82%AC; title*1*=%20rates"
/// );
/// assert_eq!(
///     pct::rfc2231::encode("title", "rates", None, 9)?.to_string(),
///     "title*=UTF-8''rates"
/// );
/// # Ok::<(), pct::rfc2231::InvalidAttribute>(())
/// ```
///
/// # Errors
///
/// [`InvalidAttribute`] when `attribute` is empty, holds a character outside [`ATTRIBUTE_CHAR`], or is `boundary` or
/// `charset`, whose extended and continued forms an [`Assembler`](crate::rfc2231::Assembler) ignores (RFC 2231 erratum
/// 3269).
pub fn encode<'a>(attribute: &'a str, value: &'a str, language: Option<Language<'a>>, max_section: usize) -> Result<Sections<'a>, InvalidAttribute> {
    if attribute.is_empty() {
        return Err(InvalidAttribute::new(InvalidAttributeKind::Empty, 0));
    }
    if let Some(index) = attribute.bytes().position(|byte| !ATTRIBUTE_CHAR.contains(byte)) {
        return Err(InvalidAttribute::new(InvalidAttributeKind::Disallowed, index));
    }
    if keeps_plain_value(attribute) {
        return Err(InvalidAttribute::new(InvalidAttributeKind::PlainOnly, 0));
    }
    let next = if VALUE.encoded_len(value) <= max_section {
        Next::Whole
    } else {
        Next::Section(0)
    };
    Ok(Sections {
        attribute,
        rest: value,
        language,
        max_section,
        next,
    })
}

/// The sections of an encoded parameter, from [`encode`]; written with [`Display`] they are joined by
/// `; `.
#[derive(Clone, Debug)]
pub struct Sections<'a> {
    /// The attribute every section is named after.
    attribute: &'a str,
    /// The value not yet in a section.
    rest: &'a str,
    /// The language of the value.
    language: Option<Language<'a>>,
    /// The most bytes of encoded value in a section.
    max_section: usize,
    /// What comes next.
    next: Next,
}

/// What a [`Sections`] yields next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    /// The whole value in one unnumbered parameter.
    Whole,
    /// The section with this number.
    Section(u32),
    /// Nothing.
    Done,
}

impl<'a> Iterator for Sections<'a> {
    type Item = Section<'a>;

    fn next(&mut self) -> Option<Section<'a>> {
        let number = match self.next {
            Next::Done => return None,
            Next::Whole => {
                self.next = Next::Done;
                return Some(Section {
                    attribute: self.attribute,
                    number: None,
                    language: self.language,
                    text: self.rest,
                });
            }
            Next::Section(number) => number,
        };
        let (text, rest) = self.rest.split_at_checked(section_len(self.rest, self.max_section))?;
        self.rest = rest;
        self.next = match number.checked_add(1) {
            Some(next) if !rest.is_empty() => Next::Section(next),
            Some(_) | None => Next::Done,
        };
        let language = if number == 0 { self.language } else { None };
        Some(Section {
            attribute: self.attribute,
            number: Some(number),
            language,
            text,
        })
    }
}

impl FusedIterator for Sections<'_> {}

impl Sections<'_> {
    /// The exact length of the remaining sections joined by `; `, as [`Display`] writes them, or `usize::MAX` when it
    /// would not fit a `usize`.
    ///
    /// ```
    /// let sections = pct::rfc2231::encode("title", "€ rates", None, 9)?;
    /// assert_eq!(sections.encoded_len(), sections.to_string().len());
    /// # Ok::<(), pct::rfc2231::InvalidAttribute>(())
    /// ```
    #[must_use]
    pub fn encoded_len(&self) -> usize {
        self.output_len()
    }

    /// Writes the remaining sections joined by `; ` into `out` and returns their length.
    /// Bytes of `out` past that length may be overwritten as well, since the escaping kernels write whole chunks.
    ///
    /// ```
    /// let sections = pct::rfc2231::encode("title", "€ rates", None, 9)?;
    /// let mut out = [0u8; 64];
    /// let len = sections.encode_to_slice(&mut out)?;
    /// assert_eq!(&out[..len], sections.to_string().as_bytes());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`BufferTooSmall`] with the length needed when `out` is too short; what `out` then holds is unspecified.
    pub fn encode_to_slice(&self, out: &mut [u8]) -> Result<usize, BufferTooSmall> {
        self.output_to_slice(out)
    }
}

impl Composite for Sections<'_> {
    fn write_to<O: Output>(&self, out: &mut O) -> fmt::Result {
        for (k, section) in self.clone().enumerate() {
            if k > 0 {
                out.write_str("; ")?;
            }
            section.write_to(out)?;
        }
        Ok(())
    }
}

impl Display for Sections<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write_to(f)
    }
}

/// The byte length of the first section of `text`: as many characters as fit `max_section` encoded bytes, and at
/// least one.
fn section_len(text: &str, max_section: usize) -> usize {
    let mut width = 0;
    let mut len = 0;
    for c in text.chars() {
        let encoded = if ATTR_CHAR.contains_char(c) { 1 } else { 3 * c.len_utf8() };
        if len > 0 && width + encoded > max_section {
            break;
        }
        width += encoded;
        len += c.len_utf8();
    }
    len
}

/// One parameter of an encoded value, written with [`Display`] as `attribute*N*=…`, or `attribute*=…`
/// for a value in one piece.
#[derive(Clone, Copy, Debug)]
pub struct Section<'a> {
    /// The attribute the section is named after.
    attribute: &'a str,
    /// The section number, unless the value is in one piece.
    number: Option<u32>,
    /// The language, written in the first section.
    language: Option<Language<'a>>,
    /// The text of the section, before encoding.
    text: &'a str,
}

impl<'a> Section<'a> {
    /// The attribute the section is named after.
    ///
    /// ```
    /// let section = pct::rfc2231::encode("title", "a b", None, 40)?
    ///     .next()
    ///     .ok_or("no section")?;
    /// assert_eq!(section.attribute(), "title");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub const fn attribute(&self) -> &'a str {
        self.attribute
    }

    /// The name of the parameter, `attribute*N*` or `attribute*`, for a writer that takes a parameter's name and its
    /// value apart.
    ///
    /// ```
    /// let names: Vec<_> = pct::rfc2231::encode("t", "abcdef", None, 3)?
    ///     .map(|section| section.name().to_string())
    ///     .collect();
    /// assert_eq!(names, ["t*0*", "t*1*"]);
    /// # Ok::<(), pct::rfc2231::InvalidAttribute>(())
    /// ```
    #[must_use]
    pub const fn name(&self) -> SectionName<'a> {
        SectionName {
            attribute: self.attribute,
            number: self.number,
        }
    }

    /// The value of the parameter, after its `=`: an RFC 8187 extended value in the first section, or in a value in one
    /// piece, and encoded text in the sections after it.
    ///
    /// ```
    /// let values: Vec<_> = pct::rfc2231::encode("t", "a b c", None, 5)?
    ///     .map(|section| section.value().to_string())
    ///     .collect();
    /// assert_eq!(values, ["UTF-8''a%20b", "%20c"]);
    /// # Ok::<(), pct::rfc2231::InvalidAttribute>(())
    /// ```
    #[must_use]
    pub const fn value(&self) -> SectionValue<'a> {
        SectionValue {
            number: self.number,
            language: self.language,
            text: self.text,
        }
    }

    /// The section number, or `None` for a value in one piece.
    ///
    /// ```
    /// let numbers: Vec<_> = pct::rfc2231::encode("t", "abcdef", None, 3)?
    ///     .map(|section| section.number())
    ///     .collect();
    /// assert_eq!(numbers, [Some(0), Some(1)]);
    /// # Ok::<(), pct::rfc2231::InvalidAttribute>(())
    /// ```
    #[must_use]
    pub const fn number(&self) -> Option<u32> {
        self.number
    }

    /// The exact length of the section, as [`Display`] writes it, or `usize::MAX` when it would not fit a `usize`.
    ///
    /// ```
    /// for section in pct::rfc2231::encode("title", "€ rates", None, 9)? {
    ///     assert_eq!(section.encoded_len(), section.to_string().len());
    /// }
    /// # Ok::<(), pct::rfc2231::InvalidAttribute>(())
    /// ```
    #[must_use]
    pub fn encoded_len(&self) -> usize {
        self.output_len()
    }

    /// Writes the section into `out` and returns its length.
    /// Bytes of `out` past that length may be overwritten as well, since the escaping kernels write whole chunks.
    ///
    /// ```
    /// let mut out = [0u8; 32];
    /// let section = pct::rfc2231::encode("t", "a b", None, 40)?
    ///     .next()
    ///     .ok_or("no section")?;
    /// let len = section.encode_to_slice(&mut out)?;
    /// assert_eq!(&out[..len], b"t*=UTF-8''a%20b");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`BufferTooSmall`] with the length needed when `out` is too short; what `out` then holds is unspecified.
    pub fn encode_to_slice(&self, out: &mut [u8]) -> Result<usize, BufferTooSmall> {
        self.output_to_slice(out)
    }
}

impl Composite for Section<'_> {
    fn write_to<O: Output>(&self, out: &mut O) -> fmt::Result {
        write!(out, "{}=", self.name())?;
        self.value().write_to(out)
    }
}

impl Display for Section<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write_to(f)
    }
}

/// The name of a [`Section`], `attribute*N*` or `attribute*` for a value in one piece, written with [`Display`]; from
/// [`Section::name`].
#[derive(Clone, Copy, Debug)]
pub struct SectionName<'a> {
    /// The attribute the section is named after.
    attribute: &'a str,
    /// The section number, unless the value is in one piece.
    number: Option<u32>,
}

impl Display for SectionName<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.attribute)?;
        f.write_str("*")?;
        match self.number {
            Some(number) => write!(f, "{number}*"),
            None => Ok(()),
        }
    }
}

/// The value of a [`Section`], after its `=`, written with [`Display`]; from [`Section::value`].
#[derive(Clone, Copy, Debug)]
pub struct SectionValue<'a> {
    /// The section number, unless the value is in one piece.
    number: Option<u32>,
    /// The language, written in the first section.
    language: Option<Language<'a>>,
    /// The text of the section, before encoding.
    text: &'a str,
}

impl SectionValue<'_> {
    /// The exact length of the value, as [`Display`] writes it, or `usize::MAX` when it would not fit a `usize`.
    ///
    /// ```
    /// for section in pct::rfc2231::encode("title", "€ rates", None, 9)? {
    ///     assert_eq!(
    ///         section.value().encoded_len(),
    ///         section.value().to_string().len()
    ///     );
    /// }
    /// # Ok::<(), pct::rfc2231::InvalidAttribute>(())
    /// ```
    #[must_use]
    pub fn encoded_len(&self) -> usize {
        self.output_len()
    }

    /// Writes the value into `out` and returns its length.
    /// Bytes of `out` past that length may be overwritten as well, since the escaping kernels write whole chunks.
    ///
    /// ```
    /// let mut out = [0u8; 32];
    /// let section = pct::rfc2231::encode("t", "a b", None, 40)?
    ///     .next()
    ///     .ok_or("no section")?;
    /// let len = section.value().encode_to_slice(&mut out)?;
    /// assert_eq!(&out[..len], b"UTF-8''a%20b");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`BufferTooSmall`] with the length needed when `out` is too short; what `out` then holds is unspecified.
    pub fn encode_to_slice(&self, out: &mut [u8]) -> Result<usize, BufferTooSmall> {
        self.output_to_slice(out)
    }
}

// The first section, or the value in one piece, is an RFC 8187 extended value; the sections after it are its encoded
// text alone.
impl Composite for SectionValue<'_> {
    fn write_to<O: Output>(&self, out: &mut O) -> fmt::Result {
        match self.number {
            None | Some(0) => EncodedValue::new(self.text, self.language).write_to(out),
            Some(_) => out.encoded(&VALUE.encode(self.text)),
        }
    }
}

impl Display for SectionValue<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write_to(f)
    }
}

/// The error of an attribute [`encode`] refuses.
///
/// ```
/// use pct::rfc2231::{InvalidAttributeKind, encode};
///
/// let error = encode("file name", "x", None, 40).unwrap_err();
/// assert_eq!(
///     (error.kind(), error.index()),
///     (InvalidAttributeKind::Disallowed, 4)
/// );
/// assert_eq!(
///     encode("Charset", "x", None, 40).unwrap_err().kind(),
///     InvalidAttributeKind::PlainOnly
/// );
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct InvalidAttribute {
    /// What is wrong.
    kind: InvalidAttributeKind,
    /// The offset of the first character not allowed, and 0 for another fault.
    index: usize,
}

impl Display for InvalidAttribute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{kind} at byte {index}", kind = self.kind, index = self.index)
    }
}

impl error::Error for InvalidAttribute {}

impl InvalidAttribute {
    /// The error `kind` at byte `index` of the attribute.
    const fn new(kind: InvalidAttributeKind, index: usize) -> InvalidAttribute {
        InvalidAttribute { kind, index }
    }

    /// What is wrong.
    #[must_use]
    pub const fn kind(&self) -> InvalidAttributeKind {
        self.kind
    }

    /// The offset of the first character not allowed, and 0 for another fault.
    #[must_use]
    pub const fn index(&self) -> usize {
        self.index
    }
}

/// Why [`encode`] refuses an attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum InvalidAttributeKind {
    /// The attribute is empty.
    Empty,
    /// A character outside [`ATTRIBUTE_CHAR`].
    Disallowed,
    /// `boundary` or `charset`, ignoring ASCII case, whose plain values RFC 2231 erratum 3269 says the mechanism must
    /// not alter, so that an [`Assembler`](crate::rfc2231::Assembler) ignores their extended and continued forms.
    PlainOnly,
}

impl Display for InvalidAttributeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InvalidAttributeKind::Empty => f.write_str("empty attribute"),
            InvalidAttributeKind::Disallowed => f.write_str("character not allowed in an attribute"),
            InvalidAttributeKind::PlainOnly => f.write_str("`boundary` and `charset` keep their plain values"),
        }
    }
}
