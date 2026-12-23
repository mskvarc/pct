//! What a decoder assumes of the escapes of its input, and what it does with a `%` that starts no escape and with a `+`.
//!
//! Each mode is a type, so that every kernel compiles once per mode with the tests it does not need left out: decoding
//! text that was validated reads no digit twice, and the other modes check the two digits after each `%` in the lanes
//! the kernel loads anyway.

/// A decoding mode.
pub(crate) trait Mode {
    /// Whether a `%` of the input may start no escape, so that the kernel checks the two bytes after each.
    const CHECKS: bool;
    /// Whether such a `%` is a fault, reported at its position, rather than kept as it is.
    const STRICT: bool;
    /// Whether a `+` becomes a space, as in a form.
    const PLUS: bool;
    /// Whether every `%` starts an escape in input that the mode has no fault to report for: in a mode that checks
    /// nothing, and in a strict one. A decoder of valid input then serves the mode, once a strict one has checked its
    /// input.
    ///
    /// Such a decoder leaves a `+` as it is, so the constant fails to compile for a mode whose `+` becomes a space but
    /// that does not keep a `%` that starts no escape. Every backend reads it for each mode it decodes, so no such mode
    /// builds.
    const AS_VALID: bool = {
        assert!(!Self::PLUS || (Self::CHECKS && !Self::STRICT), "a `+` becomes a space only in a lenient mode");
        !Self::CHECKS || Self::STRICT
    };
}

/// Input whose escapes were all validated before: no digit is checked.
pub(crate) struct Valid;

impl Mode for Valid {
    const CHECKS: bool = false;
    const STRICT: bool = false;
    const PLUS: bool = false;
}

/// Input that was never validated, decoded strictly: the first `%` that starts no escape is a fault.
#[cfg(feature = "alloc")]
pub(crate) struct Checked;

#[cfg(feature = "alloc")]
impl Mode for Checked {
    const CHECKS: bool = true;
    const STRICT: bool = true;
    const PLUS: bool = false;
}

/// The WHATWG percent-decode algorithm: a `%` that starts no escape stays as it is.
#[cfg(feature = "alloc")]
pub(crate) struct Lenient;

#[cfg(feature = "alloc")]
impl Mode for Lenient {
    const CHECKS: bool = true;
    const STRICT: bool = false;
    const PLUS: bool = false;
}

/// A field of `application/x-www-form-urlencoded`: [`Lenient`], and each `+` becomes a space.
#[cfg(feature = "alloc")]
pub(crate) struct Form;

#[cfg(feature = "alloc")]
impl Mode for Form {
    const CHECKS: bool = true;
    const STRICT: bool = false;
    const PLUS: bool = true;
}
