//! The leniencies an extended value may be parsed with.

use core::fmt;

/// The forms beyond strict RFC 8187 that [`ExtValue::parse_with`](crate::rfc8187::ExtValue::parse_with) accepts, each
/// off unless turned on.
///
/// None of them lets a malformed escape through: section 3.2.1 allows ignoring, stripping or replacing what does not
/// decode, never passing it on.
///
/// ```
/// use pct::rfc8187::{ExtValue, ParseOptions};
///
/// let options = ParseOptions::new().allow_quoted().allow_empty_charset();
/// let value = ExtValue::parse_with(r#""''abc""#, options)?;
/// assert_eq!(
///     (value.charset().as_str(), value.value().as_str()),
///     ("", "abc")
/// );
/// assert!(ExtValue::parse(r#""''abc""#).is_err());
/// # Ok::<(), pct::Rejected<&str, pct::rfc8187::ParseError>>(())
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ParseOptions {
    /// The leniencies turned on, one bit each.
    leniencies: u8,
}

/// One leniency, as its bit in [`ParseOptions`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Leniency {
    /// A value in a quoted-string.
    Quoted = 1,
    /// An empty charset.
    EmptyCharset = 2,
    /// `{` and `}` in the value.
    Rfc2231AttributeChars = 4,
    /// A malformed language, kept as written.
    MalformedLanguage = 8,
    /// A `.` or `:` in the charset: RFC 2231 takes any registered name, and registered names such as `ANSI_X3.4-1968`
    /// and `ISO_8859-1:1987` hold them.
    RegisteredCharset = 16,
}

impl ParseOptions {
    /// Strict RFC 8187: no leniency.
    pub const STRICT: ParseOptions = ParseOptions { leniencies: 0 };

    /// Every leniency above.
    pub const LENIENT: ParseOptions = ParseOptions::STRICT
        .allow_quoted()
        .allow_empty_charset()
        .allow_rfc2231_attribute_chars()
        .allow_malformed_language();

    /// The first section of an RFC 2231 value: an empty charset, `{` and `}`, a malformed language, and the `.` and `:`
    /// of registered charset names such as `ISO_8859-1:1987`.
    #[cfg(feature = "rfc2231")]
    pub(crate) const RFC2231: ParseOptions = ParseOptions::STRICT
        .allow_empty_charset()
        .allow_rfc2231_attribute_chars()
        .allow_malformed_language()
        .with(Leniency::RegisteredCharset);

    /// Strict RFC 8187, as [`ParseOptions::STRICT`].
    #[must_use]
    pub const fn new() -> ParseOptions {
        ParseOptions::STRICT
    }

    /// Accepts a value in a quoted-string, `"UTF-8''a"`, which section 3.2.2 rules out and RFC 8288 appendix B.3 decodes.
    ///
    /// The value is read in place, so a quoted-pair such as `\a` is refused, as `\` is no `attr-char`.
    ///
    /// ```
    /// use pct::rfc8187::{ExtValue, ParseOptions};
    ///
    /// let options = ParseOptions::new().allow_quoted();
    /// assert_eq!(
    ///     ExtValue::parse_with("\"UTF-8''a%20b\"", options)?.decode()?,
    ///     "a b"
    /// );
    /// assert!(ExtValue::parse_with("\"UTF-8''\\a\"", options).is_err());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub const fn allow_quoted(self) -> ParseOptions {
        self.with(Leniency::Quoted)
    }

    /// Accepts an empty charset, `''abc`, which RFC 2231 section 7 allows. [`Charset::known`] is then `None`, so
    /// decoding reports an unsupported charset and the caller decides, through
    /// [`ExtValue::decode_as`](crate::rfc8187::ExtValue::decode_as).
    ///
    /// [`Charset::known`]: crate::rfc8187::Charset::known
    ///
    /// ```
    /// use pct::rfc8187::{ExtValue, ParseOptions};
    ///
    /// assert!(ExtValue::parse("''abc").is_err());
    /// let value = ExtValue::parse_with("''abc", ParseOptions::new().allow_empty_charset())?;
    /// assert!(value.charset().known().is_none() && value.decode().is_err());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub const fn allow_empty_charset(self) -> ParseOptions {
        self.with(Leniency::EmptyCharset)
    }

    /// Accepts `{` and `}` in the value, which the RFC 2231 `attribute-char` allows and RFC 8187 section 3.2.2 removed.
    ///
    /// ```
    /// use pct::rfc8187::{ExtValue, ParseOptions};
    ///
    /// assert!(ExtValue::parse("UTF-8''{a}").is_err());
    /// let value = ExtValue::parse_with(
    ///     "UTF-8''{a}",
    ///     ParseOptions::new().allow_rfc2231_attribute_chars(),
    /// )?;
    /// assert_eq!(value.decode()?, "{a}");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub const fn allow_rfc2231_attribute_chars(self) -> ParseOptions {
        self.with(Leniency::Rfc2231AttributeChars)
    }

    /// Keeps a malformed language as written instead of failing the whole value, when it holds only characters the
    /// value may hold unescaped, as `en_US` does: [`ExtValue::language_raw`] gives it and [`ExtValue::language`] is
    /// `None`. A language with any other character is refused at the first of them.
    ///
    /// [`ExtValue::language_raw`]: crate::rfc8187::ExtValue::language_raw
    /// [`ExtValue::language`]: crate::rfc8187::ExtValue::language
    ///
    /// ```
    /// use pct::rfc8187::{ExtValue, ParseOptions};
    ///
    /// assert!(ExtValue::parse("UTF-8'en_US'a").is_err());
    /// let value = ExtValue::parse_with(
    ///     "UTF-8'en_US'a",
    ///     ParseOptions::new().allow_malformed_language(),
    /// )?;
    /// assert_eq!(value.language_raw(), Some("en_US"));
    /// assert!(value.language().is_none());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub const fn allow_malformed_language(self) -> ParseOptions {
        self.with(Leniency::MalformedLanguage)
    }

    /// The options with `leniency` turned on.
    const fn with(self, leniency: Leniency) -> ParseOptions {
        ParseOptions {
            leniencies: self.leniencies | leniency as u8,
        }
    }

    /// Whether `leniency` is on.
    pub(crate) const fn allows(self, leniency: Leniency) -> bool {
        self.leniencies & leniency as u8 != 0
    }
}

// Shows the leniencies by the names of their methods; a derive would show the bits. The leniency of RFC 2231 charset
// names has no method, and no value a caller makes has it, so it shows only where the crate set it.
impl fmt::Debug for ParseOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut options = f.debug_struct("ParseOptions");
        options
            .field("allow_quoted", &self.allows(Leniency::Quoted))
            .field("allow_empty_charset", &self.allows(Leniency::EmptyCharset))
            .field("allow_rfc2231_attribute_chars", &self.allows(Leniency::Rfc2231AttributeChars))
            .field("allow_malformed_language", &self.allows(Leniency::MalformedLanguage));
        if self.allows(Leniency::RegisteredCharset) {
            options.field("allow_registered_charset_names", &true);
        }
        options.finish()
    }
}
