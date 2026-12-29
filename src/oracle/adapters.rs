//! What the crate answers, in the types of the oracle, for the property tests and the fuzz targets, which compare the
//! two.

#[cfg(feature = "rfc2231")]
use crate::{
    oracle::{self, Assembled, Assembly, Unassembled},
    rfc2231::{Assembler, Limits, Param, ParamError},
};
use crate::{
    oracle::{Decoded, Decodings, ExtParts, Leniencies},
    rfc8187::{DecodeError, ExtValue, KnownCharset, ParseOptions},
};
use alloc::{
    borrow::Cow,
    string::{String, ToString},
};

/// The leniencies that bits 0 to 3 of `bits` turn on.
pub(crate) const fn leniencies(bits: u8) -> Leniencies {
    Leniencies {
        quoted: bits & 1 != 0,
        empty_charset: bits & 2 != 0,
        attribute_chars: bits & 4 != 0,
        malformed_language: bits & 8 != 0,
    }
}

/// The options with `leniencies` turned on, each through its setter.
pub(crate) const fn parse_options(leniencies: Leniencies) -> ParseOptions {
    let mut options = ParseOptions::new();
    if leniencies.quoted {
        options = options.allow_quoted();
    }
    if leniencies.empty_charset {
        options = options.allow_empty_charset();
    }
    if leniencies.attribute_chars {
        options = options.allow_rfc2231_attribute_chars();
    }
    if leniencies.malformed_language {
        options = options.allow_malformed_language();
    }
    options
}

/// The parts of an extended value, as the oracle gives them.
pub(crate) fn ext_parts<S: AsRef<str>>(value: &ExtValue<S>) -> ExtParts {
    ExtParts {
        charset: value.charset().as_str().to_string(),
        language_raw: value.language_raw().map(String::from),
        language: value.language().map(|language| language.as_str().to_string()),
        octets: value.octets().into_owned(),
    }
}

/// A decoding as the oracle gives it.
fn decoded(result: Result<Cow<'_, str>, DecodeError>) -> Decoded {
    result.map(Cow::into_owned).map_err(|error| (error.kind(), error.index()))
}

/// The known charsets, in the order of [`Decodings::known`].
const KNOWN: [KnownCharset; 3] = [KnownCharset::Utf8, KnownCharset::UsAscii, KnownCharset::Iso8859_1];

/// Every decoding of the extended value `value`.
pub(crate) fn ext_decodings<S: AsRef<str>>(value: &ExtValue<S>) -> Decodings {
    Decodings {
        strict: decoded(value.decode()),
        lossy: decoded(value.decode_lossy()),
        known: KNOWN.map(|charset| decoded(value.decode_as(charset))),
        #[cfg(feature = "encoding_rs")]
        any: decoded(value.decode_any_charset()),
    }
}

/// Every decoding of the RFC 2231 parameter `param`.
#[cfg(feature = "rfc2231")]
pub(crate) fn param_decodings(param: &Param<'_>) -> Decodings {
    Decodings {
        strict: decoded(param.decode()),
        lossy: decoded(param.decode_lossy()),
        known: KNOWN.map(|charset| decoded(param.decode_as(charset))),
        #[cfg(feature = "encoding_rs")]
        any: decoded(param.decode_any_charset()),
    }
}

/// The parameter `param` as the oracle assembles it, or its error with the attribute in lower case, after checking its
/// decodings against the oracle.
#[cfg(feature = "rfc2231")]
fn assembled(param: Result<Param<'_>, ParamError<'_>>) -> Result<Assembled, Unassembled> {
    match param {
        Ok(param) => {
            assert_eq!(
                param_decodings(&param),
                oracle::decodings(param.charset().map(|charset| charset.as_str()), param.octets())
            );
            Ok(Assembled {
                attribute: param.attribute().to_string(),
                charset: param.charset().map(|charset| charset.as_str().to_string()),
                language: param.language_raw().map(String::from),
                octets: param.octets().to_vec(),
            })
        }
        Err(error) => Err((error.attribute().to_ascii_lowercase(), error.section(), error.kind())),
    }
}

/// The parameters `params` pushed in order to an assembler with the limits `max_params` and `max_sections`: whether
/// each push is taken, and the assembled parameters.
#[cfg(feature = "rfc2231")]
pub(crate) fn assemble(params: &[(&str, &str)], max_params: usize, max_sections: u32) -> Assembly {
    let mut assembler = Assembler::with_limits(Limits::new().with_max_params(max_params).with_max_sections(max_sections));
    let pushes = params.iter().map(|(name, value)| assembler.push(name, value).is_ok()).collect();
    (pushes, assembler.finish().map(assembled).collect())
}
