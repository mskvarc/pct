//! The [`pct!`](crate::pct!) macro, which checks a percent-encoded string literal at compile time.

/// A `&'static` [`Pct`](crate::Pct) from a string, checked when the program compiles.
///
/// The argument is a `&'static str` constant expression, usually a literal. A `%` in it that is not followed by two
/// hex digits is a compile error, so the macro can initialise `const` and `static` items and never fails at runtime.
///
/// ```
/// use pct::{Pct, pct};
///
/// const SPACE: &Pct = pct!("%20");
/// assert_eq!(SPACE.decode_utf8()?, " ");
/// # Ok::<(), core::str::Utf8Error>(())
/// ```
///
/// ```compile_fail
/// let broken = pct::pct!("100%");
/// ```
#[macro_export]
macro_rules! pct {
    ($text:expr) => {
        const {
            match $crate::Pct::new_const($text) {
                ::core::option::Option::Some(pct) => pct,
                ::core::option::Option::None => ::core::panic!("not a percent-encoded string: a `%` is not followed by two hex digits"),
            }
        }
    };
}
