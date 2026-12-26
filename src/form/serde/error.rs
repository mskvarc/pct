//! The error of a form that does not read as the type asked for.

use crate::form::Field;
use alloc::{
    boxed::Box,
    string::{String, ToString},
};
use core::{error, fmt};
use serde::de::{self, value};

/// Why a form does not read as the type asked for, and the name it is about.
///
/// `Display` gives the message alone. The message is serde's for a name or a type that does not fit, such as
/// `` unknown field `x`, expected `q` or `page` `` and `` duplicate field `q` ``, that of the `FromStr` of a number or
/// a `bool`, or the one the type's own `Deserialize` gives. [`name`](DeserializeError::name) tells which part of the
/// form to correct.
///
/// ```
/// use pct::form;
///
/// let error = form::from_str::<Vec<(String, u8)>>("m=1&n=256").unwrap_err();
/// assert_eq!(error.to_string(), "number too large to fit in target type");
/// assert_eq!(error.name(), Some("n"));
/// ```
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct DeserializeError(Box<Defect>);

/// What a [`DeserializeError`] holds. It is behind one pointer because every value of a form is read into a `Result`
/// with the error, which the two strings would make larger than most values.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Defect {
    /// What is wrong, as `Display` gives it.
    message: String,
    /// The name that the error is about.
    name: Option<String>,
}

impl DeserializeError {
    /// An error with `message`, about `name` when it is about one.
    fn new(message: String, name: Option<&str>) -> DeserializeError {
        DeserializeError(Box::new(Defect {
            message,
            name: name.map(String::from),
        }))
    }

    /// This error, about the pair whose name is `name`. It replaces a name that the type's own `Deserialize` gave,
    /// which is not one of the form.
    #[cold]
    pub(crate) fn with_name(mut self, name: Field<'_>) -> DeserializeError {
        self.0.name = Some(name.decode_utf8_lossy().into_owned());
        self
    }

    /// The decoded name that the error is about: that of the pair whose name or value does not read, or that of the
    /// member that is missing or comes twice, as the type spells it.
    ///
    /// It is `None` when the error is about no single name or serde no longer knows it: when the form as a whole does
    /// not fit the type, when a [`Field`] is read alone, and when a value does not fit a member that serde reads from a
    /// buffer, as it does in a `#[serde(flatten)]` group.
    ///
    /// ```
    /// use pct::form;
    /// use serde::Deserialize;
    ///
    /// #[derive(Debug, Deserialize)]
    /// struct Page {
    ///     limit: u32,
    /// }
    ///
    /// let error = form::from_str::<Page>("limit=ten").unwrap_err();
    /// assert_eq!(error.name(), Some("limit"));
    /// let error = form::from_str::<Page>("offset=20").unwrap_err();
    /// assert_eq!(error.name(), Some("limit"));
    /// let error = form::from_str::<u32>("limit=10").unwrap_err();
    /// assert_eq!(error.name(), None);
    /// ```
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.0.name.as_deref()
    }
}

// Shows the two parts as fields of the error; a derive would show the box around them.
impl fmt::Debug for DeserializeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeserializeError")
            .field("message", &self.0.message)
            .field("name", &self.0.name)
            .finish()
    }
}

impl fmt::Display for DeserializeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.message)
    }
}

impl error::Error for DeserializeError {}

// serde finds a missing and a repeated member between two pairs, where no pair names it, so these two errors take the
// name here. Their messages are serde's own, from its error type.
impl de::Error for DeserializeError {
    #[cold]
    fn custom<T: fmt::Display>(message: T) -> DeserializeError {
        DeserializeError::new(message.to_string(), None)
    }

    #[cold]
    fn missing_field(name: &'static str) -> DeserializeError {
        DeserializeError::new(<value::Error as de::Error>::missing_field(name).to_string(), Some(name))
    }

    #[cold]
    fn duplicate_field(name: &'static str) -> DeserializeError {
        DeserializeError::new(<value::Error as de::Error>::duplicate_field(name).to_string(), Some(name))
    }
}
