//! The percent-encode sets of the WHATWG URL Living Standard (section 1.3, "Percent-encoded bytes"), as encoders.
//!
//! The standard fixes for each set whether a `%` of the input is escaped, so each constant is an [`Encoder`] rather
//! than a [`Set`]. The sets match the standard as of commit `a08ef586` of 2026-12-08. The standard is living: a change
//! to these sets ships in a minor release, marked as a change of behaviour, never in a patch release. Frozen output
//! comes from the RFC sets or from an encoder built by hand.
//!
//! WHATWG output is not RFC 3986 output: [`PATH`] keeps `[`, `\`, `]` and `|`, and the URL parser's sets keep a raw
//! `%`. The WHATWG percent-decode algorithm is [`decode_lenient`](crate::decode_lenient).
//!
//! ```
//! use pct::whatwg;
//!
//! assert_eq!(
//!     whatwg::COMPONENT.encode("a b&c/é").to_string(),
//!     "a%20b%26c%2F%C3%A9"
//! );
//! assert_eq!(whatwg::FORM.encode("a b+c*").to_string(), "a+b%2Bc*");
//! assert_eq!(whatwg::PATH.encode("/a b/100%").to_string(), "/a%20b/100%");
//! ```

use crate::{Encoder, NonAscii, Percent, Set, Space};
#[cfg(feature = "encoding_rs")]
use alloc::{string::String, vec::Vec};
#[cfg(feature = "encoding_rs")]
use encoding_rs::{EncoderResult, Encoding};

/// The C0 control percent-encode set: the C0 controls and every code point above U+007E. Non-ASCII characters are
/// escaped by the default [`NonAscii`] policy, so only U+007F is listed.
const C0_CONTROL_SET: Set = Set::EMPTY.add_range(0x00, 0x1F).add(0x7F);

/// The fragment percent-encode set.
const FRAGMENT_SET: Set = C0_CONTROL_SET.union(Set::from_ascii(b" \"<>`"));

/// The query percent-encode set.
const QUERY_SET: Set = C0_CONTROL_SET.union(Set::from_ascii(b" \"#<>"));

/// The special-query percent-encode set.
const SPECIAL_QUERY_SET: Set = QUERY_SET.add(b'\'');

/// The path percent-encode set.
const PATH_SET: Set = QUERY_SET.union(Set::from_ascii(b"?^`{}"));

/// The userinfo percent-encode set.
const USERINFO_SET: Set = PATH_SET.union(Set::from_ascii(b"/:;=@[\\]|"));

/// The component percent-encode set; its `%` is the encoder's [`Percent::Escape`].
const COMPONENT_SET: Set = USERINFO_SET.union(Set::from_ascii(b"$&+,"));

/// The `application/x-www-form-urlencoded` percent-encode set.
const FORM_SET: Set = COMPONENT_SET.union(Set::from_ascii(b"!'()~"));

/// The C0 control percent-encode set; `%` is kept.
pub const C0_CONTROL: Encoder = C0_CONTROL_SET.complement().encoder().with_percent(Percent::Keep);

/// The fragment percent-encode set; `%` is kept. It also keeps `#`, `[`, `\`, `]`, `^`, `{`, `|` and `}`, which
/// [`rfc3986::FRAGMENT`](crate::rfc3986::FRAGMENT) escapes.
pub const FRAGMENT: Encoder = FRAGMENT_SET.complement().encoder().with_percent(Percent::Keep);

/// The query percent-encode set, for URLs whose scheme is not special; `%` is kept. It also keeps `[`, `\`, `]`, `^`,
/// `` ` ``, `{`, `|` and `}`, which [`rfc3986::QUERY`](crate::rfc3986::QUERY) escapes.
pub const QUERY: Encoder = QUERY_SET.complement().encoder().with_percent(Percent::Keep);

/// The special-query percent-encode set, for URLs with a special scheme such as `http`; `%` is kept. It also keeps `[`,
/// `\`, `]`, `^`, `` ` ``, `{`, `|` and `}`, which [`rfc3986::QUERY`](crate::rfc3986::QUERY) escapes, and escapes `'`,
/// which it keeps.
pub const SPECIAL_QUERY: Encoder = SPECIAL_QUERY_SET.complement().encoder().with_percent(Percent::Keep);

/// The path percent-encode set; `%` is kept. It also keeps `[`, `\`, `]` and `|`, which
/// [`rfc3986::PATH`](crate::rfc3986::PATH) escapes.
pub const PATH: Encoder = PATH_SET.complement().encoder().with_percent(Percent::Keep);

/// The userinfo percent-encode set; `%` is kept. It keeps nothing that
/// [`rfc3986::USERINFO`](crate::rfc3986::USERINFO) escapes, and escapes `:`, `;` and `=`, which it keeps.
pub const USERINFO: Encoder = USERINFO_SET.complement().encoder().with_percent(Percent::Keep);

/// The component percent-encode set; `%` is escaped. The output is that of JavaScript's `encodeURIComponent()`.
pub const COMPONENT: Encoder = COMPONENT_SET.complement().encoder();

/// The `application/x-www-form-urlencoded` percent-encode set; `%` is escaped and a space becomes `+`. Only ALPHA,
/// DIGIT, `*`, `-`, `.` and `_` stay.
pub const FORM: Encoder = FORM_SET.complement().encoder().with_space(Space::Plus);

/// HTML multipart/form-data field names and filenames: only `"`, CR and LF are escaped, and non-ASCII characters
/// stay. RFC 7578 section 4.2 rules out `filename*` there, so this is the encoding a filename gets.
pub const MULTIPART_NAME: Encoder = Set::from_ascii(b"\"\r\n")
    .complement()
    .with_non_ascii(NonAscii::Keep)
    .encoder()
    .with_percent(Percent::Keep);

/// Appends `text` to `out` by the standard's "percent-encode after encoding": the octets of `text` in `encoding`, each
/// escaped as `encoder` says, and each character `encoding` cannot represent as the escaped character reference
/// `%26%23` decimal `%3B`.
///
/// This is how a URL query and a form are encoded for a page in a legacy charset. `encoding` is replaced by its
/// output encoding, so UTF-16 becomes UTF-8. Every non-ASCII octet is escaped, whatever the set of `encoder`.
///
/// ```
/// use pct::whatwg;
///
/// let mut query = String::new();
/// whatwg::encode_after_encoding(
///     encoding_rs::WINDOWS_1252,
///     "\u{2020}\u{4F60}",
///     &whatwg::SPECIAL_QUERY,
///     &mut query,
/// );
/// assert_eq!(query, "%86%26%2320320%3B");
/// ```
#[cfg(feature = "encoding_rs")]
pub fn encode_after_encoding(encoding: &'static Encoding, text: &str, encoder: &Encoder, out: &mut String) {
    let mut octets_encoder = encoding.new_encoder();
    let mut buffer = [0u8; 64];
    // The octets between two unmappable characters are escaped together, so that a `%HH` the encoder keeps is never
    // split between two buffers.
    let mut octets = Vec::new();
    let mut rest = text;
    loop {
        let (result, read, written) = octets_encoder.encode_from_utf8_without_replacement(rest, &mut buffer, true);
        rest = rest.get(read..).unwrap_or_default();
        octets.extend_from_slice(buffer.get(..written).unwrap_or_default());
        let unmappable = match result {
            EncoderResult::OutputFull => continue,
            EncoderResult::InputEmpty => None,
            EncoderResult::Unmappable(c) => Some(c),
        };
        encoder.encode_bytes(&octets).encode_into(out);
        octets.clear();
        match unmappable {
            Some(c) => push_character_reference(out, u32::from(c)),
            None => return,
        }
    }
}

/// Appends the character reference of `code_point` with its `&`, `#` and `;` escaped: `%26%23`, the decimal digits and
/// `%3B`.
#[cfg(feature = "encoding_rs")]
fn push_character_reference(out: &mut String, code_point: u32) {
    out.push_str("%26%23");
    let mut divisor = 1_000_000;
    while divisor > 0 {
        if code_point >= divisor || divisor == 1 {
            out.extend(char::from_digit(code_point / divisor % 10, 10));
        }
        divisor /= 10;
    }
    out.push_str("%3B");
}

#[cfg(test)]
mod tests {
    use crate::{
        Encoder,
        Set,
        rfc3986,
        whatwg::{C0_CONTROL, COMPONENT, FORM, FRAGMENT, MULTIPART_NAME, PATH, QUERY, SPECIAL_QUERY, USERINFO},
    };
    #[cfg(feature = "encoding_rs")]
    use crate::{Percent, whatwg::encode_after_encoding};
    #[cfg(feature = "encoding_rs")]
    use encoding_rs::WINDOWS_1252;

    /// The ASCII bytes `encoder` escapes, as text.
    fn escaped(encoder: Encoder) -> String {
        (0x20..0x7Fu8)
            .filter(|&byte| encoder.encode_bytes(&[byte]).to_string().len() == 3)
            .map(char::from)
            .collect()
    }

    #[test]
    fn printable_ascii_escaped_by_each_set_matches_the_standard() {
        assert_eq!(escaped(C0_CONTROL), "");
        assert_eq!(escaped(FRAGMENT), " \"<>`");
        assert_eq!(escaped(QUERY), " \"#<>");
        assert_eq!(escaped(SPECIAL_QUERY), " \"#'<>");
        assert_eq!(escaped(PATH), " \"#<>?^`{}");
        assert_eq!(escaped(USERINFO), " \"#/:;<=>?@[\\]^`{|}");
        assert_eq!(escaped(COMPONENT), " \"#$%&+,/:;<=>?@[\\]^`{|}");
        assert_eq!(escaped(FORM), "!\"#$%&'()+,/:;<=>?@[\\]^`{|}~");
    }

    #[test]
    fn the_differences_from_rfc3986_are_those_the_docs_name() {
        // The printable ASCII, `%` aside, that `encoder` keeps and `set` does not, and the other way round.
        let differences = |encoder: Encoder, set: Set| -> (String, String) {
            let kept = |byte: u8| encoder.encode_bytes(&[byte]).to_string().len() == 1;
            let printable = || (0x21..0x7Fu8).filter(|&byte| byte != b'%');
            (
                printable().filter(|&byte| kept(byte) && !set.contains(byte)).map(char::from).collect(),
                printable().filter(|&byte| !kept(byte) && set.contains(byte)).map(char::from).collect(),
            )
        };
        assert_eq!(differences(FRAGMENT, rfc3986::FRAGMENT), ("#[\\]^{|}".into(), String::new()));
        assert_eq!(differences(QUERY, rfc3986::QUERY), ("[\\]^`{|}".into(), String::new()));
        assert_eq!(differences(SPECIAL_QUERY, rfc3986::QUERY), ("[\\]^`{|}".into(), "'".into()));
        assert_eq!(differences(PATH, rfc3986::PATH), ("[\\]|".into(), String::new()));
        assert_eq!(differences(USERINFO, rfc3986::USERINFO), (String::new(), ":;=".into()));
    }

    #[cfg(feature = "encoding_rs")]
    #[test]
    fn kept_escapes_survive_the_encoding_buffer_and_unmappable_characters() {
        let encoder = rfc3986::UNRESERVED.encoder().with_percent(Percent::KeepEscapes);
        for pad in 58..70 {
            let text = format!("{}%41\u{4F60}%42", "a".repeat(pad));
            let mut out = String::new();
            encode_after_encoding(WINDOWS_1252, &text, &encoder, &mut out);
            assert_eq!(out, format!("{}%41%26%2320320%3B%42", "a".repeat(pad)), "{pad}");
        }
    }

    #[test]
    fn controls_and_non_ascii_follow_each_set() {
        assert_eq!(C0_CONTROL.encode("\u{1F}\u{7F}é%").to_string(), "%1F%7F%C3%A9%");
        assert_eq!(MULTIPART_NAME.encode("a\"b\r\né %").to_string(), "a%22b%0D%0Aé %");
    }
}
