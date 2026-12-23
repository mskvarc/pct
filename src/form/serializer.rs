//! The `application/x-www-form-urlencoded` serializer.

use crate::whatwg;
use alloc::string::String;
use core::fmt;
#[cfg(feature = "encoding_rs")]
use encoding_rs::{Encoding, UTF_8};

/// Appends name-value pairs to a `String` in `application/x-www-form-urlencoded` form, separated by `&`.
///
/// The serializer borrows the string, so [`finish`](Serializer::finish) gives it back and cannot run twice. Names and
/// values are encoded with [`whatwg::FORM`], in UTF-8 unless `encoding`, with the `encoding_rs` feature, names a
/// legacy charset.
///
/// ```
/// let mut body = String::from("a=1");
/// pct::form::Serializer::new(&mut body).extend_pairs([("b", "é"), ("c", "x y")]);
/// assert_eq!(body, "a=1&b=%C3%A9&c=x+y");
/// ```
pub struct Serializer<'a> {
    /// Where the pairs go.
    out: &'a mut String,
    /// The length of `out` before the first pair: a pair after it is preceded by `&`.
    start: usize,
    /// The charset of the octets that are escaped.
    #[cfg(feature = "encoding_rs")]
    encoding: &'static Encoding,
}

// Shows the charset by its name.
impl fmt::Debug for Serializer<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("Serializer");
        debug.field("out", &self.out).field("start", &self.start);
        #[cfg(feature = "encoding_rs")]
        debug.field("encoding", &format_args!("{}", self.encoding.name()));
        debug.finish()
    }
}

impl<'a> Serializer<'a> {
    /// A serializer that appends pairs to the pairs already in `out`: the first pair is preceded by `&` when `out` is
    /// not empty.
    #[must_use]
    pub const fn new(out: &'a mut String) -> Serializer<'a> {
        Serializer {
            out,
            start: 0,
            #[cfg(feature = "encoding_rs")]
            encoding: UTF_8,
        }
    }

    /// A serializer that appends pairs after the text in `out`, such as a URL up to its `?`: only the pairs it writes
    /// are separated by `&`.
    ///
    /// ```
    /// let mut url = String::from("https://example.com/search?");
    /// pct::form::Serializer::for_suffix(&mut url)
    ///     .append_pair("q", "a b")
    ///     .append_pair("n", "1");
    /// assert_eq!(url, "https://example.com/search?q=a+b&n=1");
    /// ```
    #[must_use]
    pub const fn for_suffix(out: &'a mut String) -> Serializer<'a> {
        let start = out.len();
        Serializer {
            out,
            start,
            #[cfg(feature = "encoding_rs")]
            encoding: UTF_8,
        }
    }

    /// Encodes names and values in `encoding`, as a form submitted from a page in that charset is; a character the
    /// charset cannot represent becomes an escaped character reference, `%26%23` decimal `%3B`.
    ///
    /// ```
    /// let mut body = String::new();
    /// pct::form::Serializer::new(&mut body)
    ///     .encoding(encoding_rs::WINDOWS_1252)
    ///     .append_pair("q", "é\u{4F60}");
    /// assert_eq!(body, "q=%E9%26%2320320%3B");
    /// ```
    #[cfg(feature = "encoding_rs")]
    pub const fn encoding(&mut self, encoding: &'static Encoding) -> &mut Serializer<'a> {
        self.encoding = encoding;
        self
    }

    /// Appends the pair `name=value`.
    ///
    /// ```
    /// let mut query = String::new();
    /// pct::form::Serializer::new(&mut query)
    ///     .append_pair("q", "a b&c")
    ///     .append_pair("page", "2");
    /// assert_eq!(query, "q=a+b%26c&page=2");
    /// ```
    pub fn append_pair(&mut self, name: &str, value: &str) -> &mut Serializer<'a> {
        if self.out.len() > self.start {
            self.out.push('&');
        }
        self.push_encoded(name);
        self.out.push('=');
        self.push_encoded(value);
        self
    }

    /// Appends every pair of `pairs`, in order.
    ///
    /// ```
    /// let mut query = String::new();
    /// pct::form::Serializer::new(&mut query).extend_pairs([("lang", "sl"), ("q", "€")]);
    /// assert_eq!(query, "lang=sl&q=%E2%82%AC");
    /// ```
    pub fn extend_pairs<I, N, V>(&mut self, pairs: I) -> &mut Serializer<'a>
    where
        I: IntoIterator<Item = (N, V)>,
        N: AsRef<str>,
        V: AsRef<str>,
    {
        for (name, value) in pairs {
            self.append_pair(name.as_ref(), value.as_ref());
        }
        self
    }

    /// The string with the pairs appended, which the serializer borrowed.
    ///
    /// ```
    /// let mut buffer = String::new();
    /// let mut serializer = pct::form::Serializer::new(&mut buffer);
    /// serializer.append_pair("a", "b c");
    /// assert_eq!(serializer.finish(), "a=b+c");
    /// ```
    #[must_use]
    pub const fn finish(self) -> &'a mut String {
        self.out
    }

    /// Appends `text` encoded for a form.
    fn push_encoded(&mut self, text: &str) {
        #[cfg(feature = "encoding_rs")]
        if self.encoding != UTF_8 {
            whatwg::encode_after_encoding(self.encoding, text, &whatwg::FORM, self.out);
            return;
        }
        whatwg::FORM.encode_into(text, self.out);
    }
}

#[cfg(test)]
mod tests {
    use crate::form::Serializer;
    use std::string::String;

    #[test]
    fn pairs_are_separated_by_ampersands_and_encoded_for_forms() {
        let mut body = String::new();
        Serializer::new(&mut body)
            .append_pair("", "")
            .append_pair("a b", "+&=%")
            .append_pair("é", "*-._~");
        assert_eq!(body, "=&a+b=%2B%26%3D%25&%C3%A9=*-._%7E");
    }
}
