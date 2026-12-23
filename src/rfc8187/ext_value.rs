//! An extended value, parsed once and read without parsing again.

#[cfg(feature = "encoding_rs")]
use crate::rfc8187::decode_with_encoding_rs;
use crate::{
    BufferTooSmall,
    Pct,
    Rejected,
    http,
    rfc8187::{
        Charset,
        DecodeError,
        KnownCharset,
        Language,
        ParseError,
        ParseErrorKind,
        ParseOptions,
        RFC2231_ATTRIBUTE_CHAR,
        charset::is_mime_charsetc,
        decode_known,
        decode_known_lossy,
        eq_languages,
        hash_language,
        language,
        parse_options::Leniency,
    },
};
use alloc::{borrow::Cow, string::String};
use core::{
    fmt,
    hash::{Hash, Hasher},
    str::FromStr,
};
use memchr::memchr;

/// An extended value: the text as written, generic over its storage, and where its parts lie.
///
/// `ExtValue<&str>` borrows the text and `ExtValue` owns it; [`as_borrowed`](ExtValue::as_borrowed),
/// [`into_owned`](ExtValue::into_owned) and [`into_storage`](ExtValue::into_storage) change the storage. The text is
/// checked once, by [`parse`](ExtValue::parse) or a conversion, and the parts are read without checking again.
///
/// Values compare and hash by their charsets and languages ignoring ASCII case and by their octets, whatever the
/// storage: `UTF-8''%41` equals `utf-8''A`.
///
/// ```
/// use pct::rfc8187::{ExtValue, KnownCharset};
///
/// let value = ExtValue::try_from("iso-8859-1'en'%A3%20rates")?;
/// assert_eq!(value.charset().known(), Some(KnownCharset::Iso8859_1));
/// assert_eq!(value.language_raw(), Some("en"));
/// assert_eq!(value.value().as_str(), "%A3%20rates");
/// assert_eq!(value.decode()?, "£ rates");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy)]
pub struct ExtValue<S = String> {
    /// The value as written.
    text: S,
    /// Where its parts lie.
    layout: Layout,
}

// Shows the text alone; a derive would show the layout and need `S: Debug`.
impl<S: AsRef<str>> fmt::Debug for ExtValue<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

// Charsets (RFC 2978 section 2.3) and languages (RFC 5646 section 2.1.1) compare ignoring ASCII case and values by
// their octets, so a derive, which compares the spelling, would be wrong.
impl<S: AsRef<str>, T: AsRef<str>> PartialEq<ExtValue<T>> for ExtValue<S> {
    fn eq(&self, other: &ExtValue<T>) -> bool {
        self.charset() == other.charset() && eq_languages(self.language_raw(), other.language_raw()) && self.value().eq_decoded(other.value())
    }
}

impl<S: AsRef<str>> Eq for ExtValue<S> {}

// Hashes what equality compares: the charset and the language in lower case, and the octets of the value.
impl<S: AsRef<str>> Hash for ExtValue<S> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.charset().hash(state);
        hash_language(self.language_raw(), state);
        self.value().hash_decoded(state);
    }
}

impl<S: AsRef<str>> fmt::Display for ExtValue<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self.as_str(), f)
    }
}

/// Where the parts of an extended value lie in its text: `"`, charset, `'`, language, `'`, value, `"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layout {
    /// The start of the charset: 1 after an opening quote, 0 otherwise.
    start: usize,
    /// The offset of the `'` after the charset.
    charset_end: usize,
    /// The offset of the `'` after the language.
    language_end: usize,
    /// The end of the value: before a closing quote, or the end of the text.
    end: usize,
}

impl Layout {
    /// The charset, the language as written, or `None` when it is empty, and the encoded value of `text`, the text
    /// this layout was made for.
    fn split(self, text: &str) -> (Charset<'_>, Option<&str>, &Pct) {
        let charset = Charset::from_parsed(text.get(self.start..self.charset_end).unwrap_or_default());
        let language = text.get(self.charset_end + 1..self.language_end).filter(|language| !language.is_empty());
        let value = Pct::cast(text.get(self.language_end + 1..self.end).unwrap_or_default());
        (charset, language, value)
    }
}

impl<S: AsRef<str>> ExtValue<S> {
    /// Parses `text` as strict RFC 8187.
    ///
    /// ```
    /// use pct::rfc8187::ExtValue;
    ///
    /// let owned =
    ///     ExtValue::parse(String::from("UTF-8''a%20b")).map_err(|rejected| rejected.error())?;
    /// assert_eq!(owned.decode()?, "a b");
    /// let refused = ExtValue::parse(String::from("UTF-8''a b"))
    ///     .err()
    ///     .ok_or("accepted")?;
    /// assert_eq!(refused.into_input(), "UTF-8''a b");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Rejected`], with `text` and the first defect.
    pub fn parse(text: S) -> Result<ExtValue<S>, Rejected<S, ParseError>> {
        ExtValue::parse_with(text, ParseOptions::STRICT)
    }

    /// Parses `text` with the leniencies of `options`.
    ///
    /// ```
    /// use pct::rfc8187::{ExtValue, ParseOptions};
    ///
    /// assert!(ExtValue::parse("\"UTF-8''a\"").is_err());
    /// let value = ExtValue::parse_with("\"UTF-8''a\"", ParseOptions::new().allow_quoted())?;
    /// assert_eq!(value.decode()?, "a");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Rejected`], with `text` and the first defect.
    pub fn parse_with(text: S, options: ParseOptions) -> Result<ExtValue<S>, Rejected<S, ParseError>> {
        match layout(text.as_ref(), options) {
            Ok(layout) => Ok(ExtValue { text, layout }),
            Err(error) => Err(Rejected::new(text, error)),
        }
    }

    /// The value as written, quotes included.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.text.as_ref()
    }

    /// The charset; empty only when parsed with [`ParseOptions::allow_empty_charset`].
    #[must_use]
    pub fn charset(&self) -> Charset<'_> {
        self.layout.split(self.as_str()).0
    }

    /// The language as written, or `None` when it is empty.
    ///
    /// With [`ParseOptions::allow_malformed_language`] this can be a malformed tag, which [`language`](ExtValue::language)
    /// does not return.
    #[must_use]
    pub fn language_raw(&self) -> Option<&str> {
        self.layout.split(self.as_str()).1
    }

    /// The language as an RFC 5646 tag, or `None` when it is empty or, under a lenient parse, malformed.
    #[must_use]
    pub fn language(&self) -> Option<Language<'_>> {
        Language::new(self.language_raw()?).ok()
    }

    /// The encoded value, after the second `'`.
    #[must_use]
    pub fn value(&self) -> &Pct {
        self.layout.split(self.as_str()).2
    }

    /// The decoded octets of the value, in its charset, borrowed when the value has no escape.
    #[must_use]
    pub fn octets(&self) -> Cow<'_, [u8]> {
        self.value().decode()
    }

    /// Decodes the value into `out` and returns the decoded length.
    ///
    /// ```
    /// let value = pct::rfc8187::ExtValue::parse("UTF-8''caf%C3%A9")?;
    /// let mut out = [0u8; 8];
    /// let len = value.decode_to_slice(&mut out)?;
    /// assert_eq!(&out[..len], "café".as_bytes());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`BufferTooSmall`] when `out` is shorter than the decoded value; what `out` then holds is unspecified.
    pub fn decode_to_slice(&self, out: &mut [u8]) -> Result<usize, BufferTooSmall> {
        self.value().decode_to_slice(out)
    }

    /// The value decoded strictly from its charset: UTF-8, US-ASCII or ISO-8859-1.
    ///
    /// ```
    /// use pct::rfc8187::ExtValue;
    ///
    /// assert_eq!(ExtValue::parse("UTF-8''caf%C3%A9")?.decode()?, "café");
    /// assert_eq!(
    ///     ExtValue::parse("iso-8859-1'en'%A3%20rates")?.decode()?,
    ///     "£ rates"
    /// );
    /// assert!(ExtValue::parse("UTF-8''caf%E9")?.decode().is_err());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`DecodeError`] for another charset, or for octets that are invalid in the charset.
    pub fn decode(&self) -> Result<Cow<'_, str>, DecodeError> {
        decode_known(self.charset().known(), self.octets())
    }

    /// The value decoded strictly from `charset`, whatever charset it names: an empty charset, which a lenient parse
    /// accepts, names none, so the caller chooses one.
    ///
    /// ```
    /// use pct::rfc8187::{ExtValue, KnownCharset, ParseOptions};
    ///
    /// let value = ExtValue::parse_with("''caf%C3%A9", ParseOptions::new().allow_empty_charset())?;
    /// assert!(value.decode().is_err());
    /// assert_eq!(value.decode_as(KnownCharset::Utf8)?, "café");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`DecodeError`] for octets that are invalid in `charset`.
    pub fn decode_as(&self, charset: KnownCharset) -> Result<Cow<'_, str>, DecodeError> {
        decode_known(Some(charset), self.octets())
    }

    /// The value decoded from its charset, each invalid octet or sequence replaced by U+FFFD.
    ///
    /// ```
    /// let value = pct::rfc8187::ExtValue::try_from("UTF-8''a%FF")?;
    /// assert_eq!(value.decode_lossy()?, "a\u{FFFD}");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`DecodeError`] only for a charset other than UTF-8, US-ASCII and ISO-8859-1.
    pub fn decode_lossy(&self) -> Result<Cow<'_, str>, DecodeError> {
        decode_known_lossy(self.charset().known(), self.octets())
    }

    /// The value decoded strictly from its charset, through `encoding_rs` when the crate does not know the charset.
    ///
    /// The three known charsets never go through `encoding_rs`, whose `iso-8859-1` is windows-1252.
    ///
    /// ```
    /// let value = pct::rfc8187::ExtValue::try_from("windows-1252''%80")?;
    /// assert_eq!(value.decode_any_charset()?, "€");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`DecodeError`] for a charset `encoding_rs` does not know either, or for octets that are invalid in the charset.
    #[cfg(feature = "encoding_rs")]
    pub fn decode_any_charset(&self) -> Result<Cow<'_, str>, DecodeError> {
        decode_with_encoding_rs(self.charset(), self.octets())
    }
}

impl<S> ExtValue<S> {
    /// The value over borrowed text, without parsing again.
    ///
    /// ```
    /// use pct::rfc8187::ExtValue;
    ///
    /// let owned: ExtValue = "UTF-8''a%20b".parse()?;
    /// let borrowed: ExtValue<&str> = owned.as_borrowed();
    /// assert_eq!(borrowed, owned);
    /// # Ok::<(), pct::rfc8187::ParseError>(())
    /// ```
    #[must_use]
    pub fn as_borrowed(&self) -> ExtValue<&str>
    where
        S: AsRef<str>,
    {
        ExtValue {
            text: self.as_str(),
            layout: self.layout,
        }
    }

    /// The value over its own `String`, without parsing again, so a value parsed from borrowed text outlives it. The
    /// text is moved, not copied, when the storage is already a `String` or an owned `Cow<str>`; for a storage that does
    /// not convert into `String`, such as `Arc<str>`, `as_borrowed().into_owned()` copies it. The parts are kept, so
    /// `S::into` must keep the text, as the standard string types do.
    ///
    /// ```
    /// use pct::rfc8187::ExtValue;
    /// use std::borrow::Cow;
    ///
    /// let owned: ExtValue = {
    ///     let field = String::from("UTF-8'en'a%20b");
    ///     ExtValue::parse(Cow::Borrowed(field.as_str()))
    ///         .map_err(|rejected| rejected.error())?
    ///         .into_owned()
    /// };
    /// assert_eq!(owned.language_raw(), Some("en"));
    /// assert_eq!(owned.decode()?, "a b");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn into_owned(self) -> ExtValue<String>
    where
        S: Into<String>,
    {
        ExtValue {
            text: self.text.into(),
            layout: self.layout,
        }
    }

    /// The value over storage of type `T`, made from the storage with `From`, without parsing again. The parts are
    /// kept, so `T::from` must keep the text, as the standard string types do.
    ///
    /// ```
    /// use pct::rfc8187::ExtValue;
    /// use std::sync::Arc;
    ///
    /// let shared: ExtValue<Arc<str>> = "UTF-8'en'a%20b".parse::<ExtValue>()?.into_storage();
    /// assert_eq!(shared.decode()?, "a b");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn into_storage<T: From<S> + AsRef<str>>(self) -> ExtValue<T> {
        ExtValue {
            text: T::from(self.text),
            layout: self.layout,
        }
    }

    /// The storage holding the text.
    #[must_use]
    pub fn into_inner(self) -> S {
        self.text
    }
}

impl<'a> ExtValue<&'a str> {
    /// The charset, the language as written and the encoded value, borrowed for as long as the text.
    pub(crate) fn into_parts(self) -> (Charset<'a>, Option<&'a str>, &'a Pct) {
        self.layout.split(self.text)
    }
}

impl<'a> TryFrom<&'a str> for ExtValue<&'a str> {
    type Error = ParseError;

    /// Parses `text` as strict RFC 8187, borrowing it.
    fn try_from(text: &'a str) -> Result<ExtValue<&'a str>, ParseError> {
        ExtValue::parse(text).map_err(|rejected| rejected.error())
    }
}

impl TryFrom<String> for ExtValue {
    type Error = Rejected<String, ParseError>;

    /// Parses `text` as strict RFC 8187, owning it.
    fn try_from(text: String) -> Result<ExtValue, Rejected<String, ParseError>> {
        ExtValue::parse(text)
    }
}

// Parses through the grammar; a derived `FromStr` would only forward the text to a field.
impl FromStr for ExtValue {
    type Err = ParseError;

    fn from_str(text: &str) -> Result<ExtValue, ParseError> {
        ExtValue::parse(String::from(text)).map_err(|rejected| rejected.error())
    }
}

/// The offsets of the first two `'` in `text`, which end the charset and the language of an extended value.
fn delimiters(text: &str) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let charset_end = memchr(b'\'', bytes)?;
    let language_end = charset_end + 1 + memchr(b'\'', bytes.get(charset_end + 1..)?)?;
    Some((charset_end, language_end))
}

/// Where the parts of `text` lie, as `options` allows them.
fn layout(text: &str, options: ParseOptions) -> Result<Layout, ParseError> {
    let (start, end) = match text.strip_prefix('"') {
        None => (0, text.len()),
        Some(_) if !options.allows(Leniency::Quoted) => return Err(ParseError::new(ParseErrorKind::Quoted, 0)),
        Some(rest) if rest.ends_with('"') => (1, text.len() - 1),
        Some(_) => return Err(ParseError::new(ParseErrorKind::UnterminatedQuote, text.len())),
    };
    let inner = text.get(start..end).unwrap_or_default();
    let (charset_end, language_end) = delimiters(inner).ok_or(ParseError::new(ParseErrorKind::MissingDelimiter, text.len()))?;
    let charset = inner.get(..charset_end).unwrap_or_default();
    if charset.is_empty() && !options.allows(Leniency::EmptyCharset) {
        return Err(ParseError::new(ParseErrorKind::EmptyCharset, start));
    }
    if let Some(at) = charset
        .bytes()
        .position(|byte| !(is_mime_charsetc(byte) || matches!(byte, b'.' | b':') && options.allows(Leniency::RegisteredCharset)))
    {
        return Err(ParseError::new(ParseErrorKind::InvalidCharset, start + at));
    }
    let set = if options.allows(Leniency::Rfc2231AttributeChars) {
        RFC2231_ATTRIBUTE_CHAR
    } else {
        http::ATTR_CHAR
    };
    let language = inner.get(charset_end + 1..language_end).unwrap_or_default();
    // A malformed language kept as written holds value characters alone, so its error is at the first other one.
    let defect = if language.is_empty() {
        None
    } else if options.allows(Leniency::MalformedLanguage) {
        language.bytes().position(|byte| !set.contains(byte))
    } else {
        language::defect(language)
    };
    if let Some(offset) = defect {
        return Err(ParseError::new(ParseErrorKind::InvalidLanguage, start + charset_end + 1 + offset));
    }
    let value_start = start + language_end + 1;
    Pct::new_in(inner.get(language_end + 1..).unwrap_or_default(), &set)
        .map_err(|error| ParseError::new(ParseErrorKind::of_value(error.kind()), value_start + error.index()))?;
    Ok(Layout {
        start,
        charset_end: start + charset_end,
        language_end: start + language_end,
        end,
    })
}
