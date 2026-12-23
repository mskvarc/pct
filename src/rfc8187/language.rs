//! The language of an extended value.

use crate::rfc8187::hash_ignoring_ascii_case;
use core::{
    error,
    fmt,
    hash::{Hash, Hasher},
};
use endonym::tag::LanguageTag;

/// A well-formed RFC 5646 language tag, spelled as written, as in `UTF-8'de-CH'…`.
///
/// Tags compare and hash ignoring ASCII case (RFC 5646 section 2.1.1). Well-formedness is all RFC 8187 asks for; for
/// its subtags, registry validity or canonical form, parse [`as_str`](Language::as_str) with a language-tag crate.
///
/// ```
/// use pct::rfc8187::Language;
///
/// let de = Language::new("de-CH")?;
/// assert_eq!(de.as_str(), "de-CH");
/// assert_eq!(Language::new("DE-ch"), Ok(de));
/// assert_eq!(
///     Language::new("en_US").map_err(|error| error.index()),
///     Err(2)
/// );
/// # Ok::<(), pct::rfc8187::InvalidLanguage>(())
/// ```
#[derive(Clone, Copy)]
pub struct Language<'a>(&'a str);

impl<'a> Language<'a> {
    /// `text` as a language tag, if it is a well-formed RFC 5646 `Language-Tag`.
    ///
    /// # Errors
    ///
    /// [`InvalidLanguage`] with the offset of the first defect.
    pub fn new(text: &'a str) -> Result<Language<'a>, InvalidLanguage> {
        match defect(text) {
            None => Ok(Language(text)),
            Some(index) => Err(InvalidLanguage { index }),
        }
    }

    /// The tag as written.
    #[must_use]
    pub const fn as_str(&self) -> &'a str {
        self.0
    }
}

/// Whether the languages `a` and `b`, as written, are equal ignoring ASCII case (RFC 5646 section 2.1.1).
pub(crate) const fn eq_languages(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        (None, None) => true,
        (Some(_), None) | (None, Some(_)) => false,
    }
}

/// Hashes the language as written in lower case, so that languages equal ignoring ASCII case hash equally.
pub(crate) fn hash_language<H: Hasher>(language: Option<&str>, state: &mut H) {
    language.is_some().hash(state);
    if let Some(language) = language {
        hash_ignoring_ascii_case(language, state);
    }
}

/// Where a language tag is malformed: the offset of its first defect, as `endonym` finds it.
pub(crate) fn defect(text: &str) -> Option<usize> {
    LanguageTag::try_from(text).err().map(|error| error.offset())
}

// Shows the tag alone; a derive would wrap it in `Language(..)`.
impl fmt::Debug for Language<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.0, f)
    }
}

impl fmt::Display for Language<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

// Tags compare ignoring ASCII case, so a derive, which compares the spelling, would be wrong.
impl PartialEq for Language<'_> {
    fn eq(&self, other: &Language<'_>) -> bool {
        self.0.eq_ignore_ascii_case(other.0)
    }
}

impl Eq for Language<'_> {}

// Hashes the lowercase spelling, so that tags equal ignoring case hash equally.
impl Hash for Language<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        hash_ignoring_ascii_case(self.0, state);
    }
}

impl<'a> TryFrom<&'a str> for Language<'a> {
    type Error = InvalidLanguage;

    /// `text` as a language tag, as [`Language::new`] checks it.
    fn try_from(text: &'a str) -> Result<Language<'a>, InvalidLanguage> {
        Language::new(text)
    }
}

/// A text that is no well-formed RFC 5646 language tag, with the byte offset of its first defect.
///
/// ```
/// use pct::rfc8187::Language;
///
/// let error = Language::new("en_US").unwrap_err();
/// assert_eq!(error.index(), 2);
/// assert_eq!(error.to_string(), "malformed language tag at byte 2");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct InvalidLanguage {
    /// The offset of the first defect.
    index: usize,
}

impl InvalidLanguage {
    /// The byte offset of the first defect in the text.
    #[must_use]
    pub const fn index(&self) -> usize {
        self.index
    }
}

impl fmt::Display for InvalidLanguage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "malformed language tag at byte {index}", index = self.index)
    }
}

impl error::Error for InvalidLanguage {}
