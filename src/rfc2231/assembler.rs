//! The assembly of the parameters of one header field into whole values.

use crate::rfc2231::{Param, ParamError, ParamName, keeps_plain_value, param, parse_name};
use alloc::vec::{IntoIter, Vec};
use core::{
    cmp::Ordering,
    error,
    fmt,
    iter::{FusedIterator, Peekable},
};

/// Collects the extended parameters of one header field, in any order, and joins the sections of each attribute.
///
/// ```
/// use pct::rfc2231::{Assembler, ParamErrorKind};
///
/// let mut assembler = Assembler::new();
/// for (name, value) in [
///     ("title*0", "a "),
///     ("TITLE*1", "b"),
///     ("note*", "UTF-8''x"),
///     ("note*0", "y"),
/// ] {
///     assembler.push(name, value)?;
/// }
/// let mut params = assembler.finish();
/// assert_eq!(
///     params
///         .next()
///         .map(|param| param.map_err(|error| error.kind())),
///     Some(Err(ParamErrorKind::Ambiguous))
/// );
/// assert_eq!(
///     params
///         .next()
///         .map(|param| param.map(|param| param.decode().map(|text| text.into_owned()))),
///     Some(Ok(Ok("a b".into())))
/// );
/// # Ok::<(), pct::rfc2231::LimitExceeded>(())
/// ```
#[derive(Clone, Debug, Default)]
pub struct Assembler<'a> {
    /// The extended parameters pushed so far.
    parts: Vec<Part<'a>>,
    /// The caps on parameters and sections.
    limits: Limits,
}

/// One extended parameter: its parsed name and its value.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Part<'a> {
    /// The parsed name.
    pub(crate) name: ParamName<'a>,
    /// The value, without quoted-string syntax.
    pub(crate) value: &'a str,
}

impl<'a> Assembler<'a> {
    /// An assembler with the default [`Limits`].
    #[must_use]
    pub const fn new() -> Assembler<'a> {
        Assembler::with_limits(Limits::DEFAULT)
    }

    /// An assembler with the limits `limits`.
    ///
    /// ```
    /// use pct::rfc2231::{Assembler, Limits, ParamErrorKind};
    ///
    /// let mut assembler = Assembler::with_limits(Limits::new().with_max_sections(2));
    /// for (name, value) in [("t*0", "a"), ("t*1", "b"), ("t*2", "c")] {
    ///     assembler.push(name, value)?;
    /// }
    /// let kind = assembler
    ///     .finish()
    ///     .next()
    ///     .and_then(|param| param.err())
    ///     .map(|error| error.kind());
    /// assert_eq!(kind, Some(ParamErrorKind::TooManySections));
    /// # Ok::<(), pct::rfc2231::LimitExceeded>(())
    /// ```
    #[must_use]
    pub const fn with_limits(limits: Limits) -> Assembler<'a> {
        Assembler { parts: Vec::new(), limits }
    }

    /// Takes the parameter `name=value` of the header field; `value` has any quoted-string syntax removed.
    ///
    /// A name without `*`, and a name that is no RFC 2231 name, is ignored: the plain value stays the caller's. So are
    /// the extended and continued forms of `boundary` and `charset`, which RFC 2231 erratum 3269 says the mechanism
    /// must not alter; a parser that took them would read another boundary or charset than one that does not.
    /// [`encode`](crate::rfc2231::encode) refuses to write them.
    ///
    /// ```
    /// let mut assembler = pct::rfc2231::Assembler::new();
    /// assembler.push("title*", "UTF-8''caf%C3%A9")?;
    /// assembler.push("title", "cafe")?;
    /// assembler.push("boundary*", "''x")?;
    /// assert_eq!(assembler.finish().count(), 1);
    /// # Ok::<(), pct::rfc2231::LimitExceeded>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`LimitExceeded`] when the assembler already holds as many extended parameters as its limits allow.
    pub fn push(&mut self, name: &'a str, value: &'a str) -> Result<(), LimitExceeded> {
        let Some(name) = parse_name(name).filter(|name| (name.extended || name.section.is_some()) && !keeps_plain_value(name.attribute)) else {
            return Ok(());
        };
        if self.parts.len() >= self.limits.params {
            return Err(LimitExceeded { limit: self.limits.params });
        }
        self.parts.push(Part { name, value });
        Ok(())
    }

    /// The assembled parameters, one per attribute, in the order of the attributes ignoring ASCII case.
    ///
    /// ```
    /// let mut assembler = pct::rfc2231::Assembler::new();
    /// for (name, value) in [
    ///     ("title*1", "b"),
    ///     ("Title*0", "a"),
    ///     ("author*", "UTF-8''%C3%A9"),
    /// ] {
    ///     assembler.push(name, value)?;
    /// }
    /// let mut values = Vec::new();
    /// for param in assembler.finish() {
    ///     values.push(param?.decode()?.into_owned());
    /// }
    /// assert_eq!(values, ["é", "ab"]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn finish(mut self) -> Params<'a> {
        self.parts
            .sort_by(|a, b| compare_attributes(a.name.attribute, b.name.attribute).then(a.name.section.cmp(&b.name.section)));
        Params {
            parts: self.parts.into_iter().peekable(),
            sections: self.limits.sections,
        }
    }
}

/// `a` and `b` in the order of their ASCII-lowercase bytes.
fn compare_attributes(a: &str, b: &str) -> Ordering {
    a.bytes()
        .map(|byte| byte.to_ascii_lowercase())
        .cmp(b.bytes().map(|byte| byte.to_ascii_lowercase()))
}

/// The assembled parameters, from [`Assembler::finish`]: each attribute's value, or the error that makes it
/// ambiguous or invalid, so that one broken attribute does not hide the others.
#[derive(Clone, Debug)]
pub struct Params<'a> {
    /// The parts, sorted by attribute and section.
    parts: Peekable<IntoIter<Part<'a>>>,
    /// The most sections an attribute may have.
    sections: u32,
}

impl<'a> Iterator for Params<'a> {
    type Item = Result<Param<'a>, ParamError<'a>>;

    fn next(&mut self) -> Option<Result<Param<'a>, ParamError<'a>>> {
        let first = self.parts.next()?;
        let mut group = Vec::from([first]);
        while let Some(part) = self.parts.next_if(|part| part.name.attribute.eq_ignore_ascii_case(first.name.attribute)) {
            group.push(part);
        }
        Some(param::assemble(&group, self.sections))
    }
}

impl FusedIterator for Params<'_> {}

/// The caps an [`Assembler`] keeps to, against header fields built to exhaust memory or time.
///
/// ```
/// use pct::rfc2231::{Assembler, Limits};
///
/// let mut assembler = Assembler::with_limits(Limits::new().with_max_params(1));
/// assembler.push("a*", "''x")?;
/// assert!(assembler.push("b*", "''y").is_err());
/// # Ok::<(), pct::rfc2231::LimitExceeded>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Limits {
    /// The most extended parameters an assembler takes.
    params: usize,
    /// The most sections one attribute may have.
    sections: u32,
}

impl Limits {
    /// 1 000 parameters per assembler and 64 sections per attribute.
    pub const DEFAULT: Limits = Limits { params: 1_000, sections: 64 };

    /// The default limits, [`Limits::DEFAULT`].
    #[must_use]
    pub const fn new() -> Limits {
        Limits::DEFAULT
    }

    /// The limits with at most `params` extended parameters per assembler.
    ///
    /// ```
    /// let limits = pct::rfc2231::Limits::new().with_max_params(10);
    /// assert_eq!((limits.max_params(), limits.max_sections()), (10, 64));
    /// ```
    #[must_use]
    pub const fn with_max_params(self, params: usize) -> Limits {
        Limits { params, ..self }
    }

    /// The limits with at most `sections` sections per attribute.
    ///
    /// ```
    /// let limits = pct::rfc2231::Limits::new().with_max_sections(4);
    /// assert_eq!((limits.max_params(), limits.max_sections()), (1_000, 4));
    /// ```
    #[must_use]
    pub const fn with_max_sections(self, sections: u32) -> Limits {
        Limits { sections, ..self }
    }

    /// The most extended parameters an assembler takes.
    #[must_use]
    pub const fn max_params(&self) -> usize {
        self.params
    }

    /// The most sections one attribute may have.
    #[must_use]
    pub const fn max_sections(&self) -> u32 {
        self.sections
    }
}

// The default limits are not zero, which a derive would give.
impl Default for Limits {
    fn default() -> Limits {
        Limits::DEFAULT
    }
}

/// The error of a parameter pushed to an [`Assembler`] that already holds as many as its limits allow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LimitExceeded {
    /// The number of extended parameters the assembler holds at most.
    limit: usize,
}

impl fmt::Display for LimitExceeded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "more than {limit} extended parameters", limit = self.limit)
    }
}

impl error::Error for LimitExceeded {}

impl LimitExceeded {
    /// The limit that was reached.
    #[must_use]
    pub const fn limit(&self) -> usize {
        self.limit
    }
}
