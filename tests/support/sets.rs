//! The `percent-encoding` sets that the tests and the benchmarks compare with.

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC};

/// Everything but RFC 3986 `unreserved` escaped, the set `urlencoding` always uses, as `percent-encoding` builds it.
pub(crate) const NOT_UNRESERVED: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');
