//! One assembled parameter, and the error of an attribute whose sections do not assemble.

#[cfg(feature = "encoding_rs")]
use crate::rfc8187::decode_with_encoding_rs;
use crate::{
    Pct,
    rfc2231::{ATTRIBUTE_CHAR, assembler::Part},
    rfc8187::{
        Charset,
        DecodeError,
        ExtValue,
        KnownCharset,
        Language,
        ParseErrorKind,
        ParseOptions,
        decode_known,
        decode_known_lossy,
        eq_languages,
        hash_ignoring_ascii_case,
        hash_language,
    },
};
use alloc::{borrow::Cow, vec::Vec};
use core::{
    error,
    fmt,
    hash::{Hash, Hasher},
};

/// One parameter with its sections joined: the attribute, the charset and language of section 0, and the octets.
/// Parameters compare and hash by all four, the attributes, charsets and languages ignoring ASCII case.
#[derive(Clone, Debug)]
pub struct Param<'a> {
    /// The attribute, as written in section 0.
    attribute: &'a str,
    /// The charset of section 0, empty when blank; `None` when section 0 is not extended.
    charset: Option<Charset<'a>>,
    /// The language of section 0, as written, if not blank.
    language: Option<&'a str>,
    /// The joined octets.
    octets: Cow<'a, [u8]>,
}

impl<'a> Param<'a> {
    /// The attribute, as written in section 0.
    #[must_use]
    pub const fn attribute(&self) -> &'a str {
        self.attribute
    }

    /// The charset of section 0: empty when it is blank, and `None` when section 0 is not extended.
    #[must_use]
    pub const fn charset(&self) -> Option<Charset<'a>> {
        self.charset
    }

    /// The language as written, or `None` when it is blank.
    #[must_use]
    pub const fn language_raw(&self) -> Option<&'a str> {
        self.language
    }

    /// The language as an RFC 5646 tag, or `None` when it is blank or malformed.
    #[must_use]
    pub fn language(&self) -> Option<Language<'a>> {
        Language::new(self.language?).ok()
    }

    /// The octets of all sections, joined.
    #[must_use]
    pub fn octets(&self) -> &[u8] {
        &self.octets
    }

    /// The octets of all sections, joined, borrowed from the header when there was nothing to join or decode.
    #[must_use]
    pub fn into_octets(self) -> Cow<'a, [u8]> {
        self.octets
    }

    /// The value decoded strictly from its charset, as [`ExtValue::decode`] does, and as UTF-8 when section 0 is not
    /// extended.
    ///
    /// ```
    /// let mut assembler = pct::rfc2231::Assembler::new();
    /// assembler.push("title*0*", "iso-8859-1'en'%A3%20")?;
    /// assembler.push("title*1", "rates")?;
    /// let param = assembler.finish().next().ok_or("no parameter")??;
    /// assert_eq!(param.decode()?, "£ rates");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`DecodeError`] for a blank charset, which RFC 2231 section 4 rules out as a way to name a default, for a
    /// charset other than UTF-8, US-ASCII and ISO-8859-1, and for octets that are invalid in the charset.
    pub fn decode(&self) -> Result<Cow<'_, str>, DecodeError> {
        decode_known(self.known_charset(), Cow::Borrowed(&self.octets))
    }

    /// The value decoded strictly from `charset`, whatever charset section 0 names: a blank charset names none, so the
    /// caller chooses one.
    ///
    /// ```
    /// use pct::rfc8187::KnownCharset;
    ///
    /// let mut assembler = pct::rfc2231::Assembler::new();
    /// assembler.push("title*", "''caf%E9")?;
    /// let param = assembler.finish().next().ok_or("no parameter")??;
    /// assert!(param.decode().is_err());
    /// assert_eq!(param.decode_as(KnownCharset::Iso8859_1)?, "café");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`DecodeError`] for octets that are invalid in `charset`.
    pub fn decode_as(&self, charset: KnownCharset) -> Result<Cow<'_, str>, DecodeError> {
        decode_known(Some(charset), Cow::Borrowed(&self.octets))
    }

    /// The value decoded from its charset, each invalid octet or sequence replaced by U+FFFD.
    ///
    /// ```
    /// let mut assembler = pct::rfc2231::Assembler::new();
    /// assembler.push("title*", "UTF-8''caf%E9")?;
    /// let param = assembler.finish().next().ok_or("no parameter")??;
    /// assert!(param.decode().is_err());
    /// assert_eq!(param.decode_lossy()?, "caf\u{FFFD}");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`DecodeError`] only for a charset other than UTF-8, US-ASCII and ISO-8859-1.
    pub fn decode_lossy(&self) -> Result<Cow<'_, str>, DecodeError> {
        decode_known_lossy(self.known_charset(), Cow::Borrowed(&self.octets))
    }

    /// The value decoded strictly from its charset, through `encoding_rs` when the crate does not know the charset.
    ///
    /// ```
    /// let mut assembler = pct::rfc2231::Assembler::new();
    /// assembler.push("title*", "windows-1252''%80%20rates")?;
    /// let param = assembler.finish().next().ok_or("no parameter")??;
    /// assert!(param.decode().is_err());
    /// assert_eq!(param.decode_any_charset()?, "€ rates");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`DecodeError`] for a charset `encoding_rs` does not know either, or for octets that are invalid in the charset.
    #[cfg(feature = "encoding_rs")]
    pub fn decode_any_charset(&self) -> Result<Cow<'_, str>, DecodeError> {
        match self.charset {
            Some(charset) => decode_with_encoding_rs(charset, Cow::Borrowed(&self.octets)),
            None => self.decode(),
        }
    }

    /// The charset to decode with: UTF-8 when section 0 is not extended, none when the charset is blank.
    fn known_charset(&self) -> Option<KnownCharset> {
        self.charset.map_or(Some(KnownCharset::Utf8), |charset| charset.known())
    }
}

// Attributes (RFC 2045 section 5.1), charsets (RFC 2978 section 2.3) and languages (RFC 5646 section 2.1.1) compare
// ignoring ASCII case, so a derive, which compares the spelling, would be wrong.
impl PartialEq for Param<'_> {
    fn eq(&self, other: &Param<'_>) -> bool {
        self.attribute.eq_ignore_ascii_case(other.attribute)
            && self.charset == other.charset
            && eq_languages(self.language, other.language)
            && self.octets == other.octets
    }
}

impl Eq for Param<'_> {}

// Hashes what equality compares: the attribute, the charset and the language in lower case, and the octets.
impl Hash for Param<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        hash_ignoring_ascii_case(self.attribute, state);
        self.charset.hash(state);
        hash_language(self.language, state);
        self.octets.hash(state);
    }
}

/// Why the sections of an attribute do not assemble into one value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ParamError<'a> {
    /// The attribute, as written in its first part.
    attribute: &'a str,
    /// The section where the defect is, if it is in one.
    section: Option<u32>,
    /// What is wrong.
    kind: ParamErrorKind,
}

impl fmt::Display for ParamError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{kind} in parameter `{attribute}`", kind = self.kind, attribute = self.attribute)
    }
}

impl error::Error for ParamError<'_> {}

impl<'a> ParamError<'a> {
    /// The attribute, as written in its first part.
    #[must_use]
    pub const fn attribute(&self) -> &'a str {
        self.attribute
    }

    /// The section where the defect is; `None` for a defect of the whole attribute ([`Ambiguous`],
    /// [`MissingFirstSection`] and [`TooManySections`]) or of an unsectioned `name*`.
    ///
    /// [`Ambiguous`]: ParamErrorKind::Ambiguous
    /// [`MissingFirstSection`]: ParamErrorKind::MissingFirstSection
    /// [`TooManySections`]: ParamErrorKind::TooManySections
    #[must_use]
    pub const fn section(&self) -> Option<u32> {
        self.section
    }

    /// What is wrong.
    #[must_use]
    pub const fn kind(&self) -> ParamErrorKind {
        self.kind
    }
}

/// What keeps the sections of an attribute from assembling.
///
/// When an attribute has several defects, the first in this order is reported: [`Ambiguous`],
/// [`MissingFirstSection`], [`RepeatedSection`] at the lowest repeated number, [`TooManySections`], and then the first
/// defect of the sections in the order of their numbers.
///
/// [`Ambiguous`]: ParamErrorKind::Ambiguous
/// [`MissingFirstSection`]: ParamErrorKind::MissingFirstSection
/// [`RepeatedSection`]: ParamErrorKind::RepeatedSection
/// [`TooManySections`]: ParamErrorKind::TooManySections
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ParamErrorKind {
    /// `name*` together with a numbered section such as `name*0` or `name*3`, or `name*` twice: the value is ambiguous.
    Ambiguous,
    /// A section number given twice before the first missing section; repeats after it are dropped with the rest.
    RepeatedSection,
    /// No section 0.
    MissingFirstSection,
    /// More sections than the limits allow, counted from section 0 up to the first missing number.
    TooManySections,
    /// An extended section 0 without the two `'` after the charset and the language.
    MissingDelimiter,
    /// A character that no charset name holds.
    InvalidCharset,
    /// A `%` in an extended section that is not followed by two hex digits.
    InvalidEscape,
    /// A character an extended section may not hold unescaped, a language that is no language tag, or an extended
    /// section in quotes, which RFC 2231 does not allow. Quotes are refused before the charset and the delimiters are
    /// read, so `name*0*="UTF-8''a"` is refused as this kind and not as [`MissingDelimiter`] or [`InvalidCharset`].
    ///
    /// [`MissingDelimiter`]: ParamErrorKind::MissingDelimiter
    /// [`InvalidCharset`]: ParamErrorKind::InvalidCharset
    Disallowed,
}

impl fmt::Display for ParamErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParamErrorKind::Ambiguous => f.write_str("ambiguous value"),
            ParamErrorKind::RepeatedSection => f.write_str("repeated section"),
            ParamErrorKind::MissingFirstSection => f.write_str("no section 0"),
            ParamErrorKind::TooManySections => f.write_str("too many sections"),
            ParamErrorKind::MissingDelimiter => f.write_str("missing `'`"),
            ParamErrorKind::InvalidCharset => f.write_str("character not allowed in a charset"),
            ParamErrorKind::InvalidEscape => f.write_str("`%` not followed by two hex digits"),
            ParamErrorKind::Disallowed => f.write_str("character not allowed in an extended value"),
        }
    }
}

/// Joins the parts of one attribute, sorted by section, into its parameter.
pub(crate) fn assemble<'a>(group: &[Part<'a>], max_sections: u32) -> Result<Param<'a>, ParamError<'a>> {
    let attribute = group.first().map_or("", |part| part.name.attribute);
    let error = |section, kind| ParamError { attribute, section, kind };
    let unsectioned = group.iter().take_while(|part| part.name.section.is_none()).count();
    let sections = group.get(unsectioned..).unwrap_or_default();
    match (group.get(..unsectioned).unwrap_or_default(), sections) {
        ([single], []) => return initial(single, error),
        ([], _) => {}
        ([_, ..], _) => return Err(error(None, ParamErrorKind::Ambiguous)),
    }
    let run = sections
        .iter()
        .zip(0..)
        .take_while(|(part, expected)| part.name.section.is_some_and(|section| section <= *expected))
        .count();
    let run = sections.get(..run).unwrap_or_default();
    if let Some(pair) = run.windows(2).find(|pair| matches!(pair, [a, b] if a.name.section == b.name.section)) {
        return Err(error(pair.first().and_then(|part| part.name.section), ParamErrorKind::RepeatedSection));
    }
    let Some((first, rest)) = run.split_first() else {
        return Err(error(None, ParamErrorKind::MissingFirstSection));
    };
    if run.len() > usize::try_from(max_sections).unwrap_or(usize::MAX) {
        return Err(error(None, ParamErrorKind::TooManySections));
    }
    let mut param = initial(first, error)?;
    if rest.is_empty() {
        return Ok(param);
    }
    let mut octets = Vec::from(param.octets);
    for part in rest {
        if part.name.extended {
            let pct =
                Pct::new_in(part.value, &ATTRIBUTE_CHAR).map_err(|invalid| error(part.name.section, param_kind(ParseErrorKind::of_value(invalid.kind()))))?;
            octets.extend_from_slice(&pct.decode());
        } else {
            octets.extend_from_slice(part.value.as_bytes());
        }
    }
    param.octets = Cow::Owned(octets);
    Ok(param)
}

/// The parameter of section 0 or of an unsectioned `name*`: `charset'language'value` when extended, the value as it
/// is otherwise.
fn initial<'a>(part: &Part<'a>, error: impl Fn(Option<u32>, ParamErrorKind) -> ParamError<'a>) -> Result<Param<'a>, ParamError<'a>> {
    let attribute = part.name.attribute;
    if !part.name.extended {
        return Ok(Param {
            attribute,
            charset: None,
            language: None,
            octets: Cow::Borrowed(part.value.as_bytes()),
        });
    }
    let value = ExtValue::parse_with(part.value, ParseOptions::RFC2231).map_err(|rejected| error(part.name.section, param_kind(rejected.error().kind())))?;
    let (charset, language, pct) = value.into_parts();
    let charset = Some(charset);
    Ok(Param {
        attribute,
        charset,
        language,
        octets: pct.decode(),
    })
}

/// The kind of a parameter error for a section that is no valid extended value, from the kind of its RFC 8187 error.
const fn param_kind(kind: ParseErrorKind) -> ParamErrorKind {
    match kind {
        ParseErrorKind::MissingDelimiter => ParamErrorKind::MissingDelimiter,
        ParseErrorKind::EmptyCharset | ParseErrorKind::InvalidCharset => ParamErrorKind::InvalidCharset,
        ParseErrorKind::InvalidEscape => ParamErrorKind::InvalidEscape,
        ParseErrorKind::Quoted | ParseErrorKind::UnterminatedQuote | ParseErrorKind::InvalidLanguage | ParseErrorKind::Disallowed => ParamErrorKind::Disallowed,
    }
}
