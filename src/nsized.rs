use core::{
    cmp::Ordering,
    fmt::{self, Debug, Display, Formatter},
    hash::{Hash, Hasher},
};

use crate::{
    InvalidPctString,
    rfc3986::{Chunk, normalize_escape},
    util::{HEX_VAL, find_percent},
};

#[cfg(feature = "std")]
use crate::PctString;

/// Percent-Encoded string slice.
///
/// This is the equivalent of [`str`] for percent-encoded strings.
/// This is an *unsized* type, meaning that it must always be used behind a
/// pointer like `&` or [`Box`]. For an owned version of this type,
/// see [`PctString`].
///
/// # Examples
///
/// ```
/// use pct::PctStr;
///
/// let buffer = "Hello%20World%21";
/// let pct_str = PctStr::new(buffer).unwrap();
///
/// // You can compare percent-encoded strings with a regular string.
/// assert!(pct_str == "Hello World!");
///
/// // The underlying string is unchanged.
/// assert!(pct_str.as_str() == "Hello%20World%21");
///
/// // Just as a regular string, you can iterate over the
/// // encoded characters of `pct_str` with [`PctStr::chars`].
/// for c in pct_str.chars() {
///   print!("{}", c);
/// }
///
/// // You can decode the string and every remove percent-encoded characters
/// // with the [`PctStr::decode`] method.
/// let decoded_string: String = pct_str.decode();
/// println!("{}", decoded_string);
/// ```
pub struct PctStr([u8]);

impl PctStr {
    /// Create a new percent-encoded string slice.
    ///
    /// The input is checked with [`PctStr::validate`]. If the check fails, a
    /// [`InvalidPctString`] error is returned.
    pub fn new<S: AsRef<[u8]> + ?Sized>(input: &S) -> Result<&PctStr, InvalidPctString<&S>> {
        let input_bytes = input.as_ref();
        if find_percent(input_bytes).is_none() {
            return match core::str::from_utf8(input_bytes) {
                Ok(_) => Ok(unsafe { Self::new_unchecked(input_bytes) }),
                Err(_) => Err(InvalidPctString(input)),
            };
        }
        match validate_fast(input_bytes) {
            FastCheck::Valid => Ok(unsafe { Self::new_unchecked(input_bytes) }),
            FastCheck::Invalid => Err(InvalidPctString(input)),
            FastCheck::NeedsFullCheck => {
                // The input is a slice, so its own UTF-8 check can run on it
                // whole; only the decoded bytes need streaming.
                if core::str::from_utf8(input_bytes).is_ok() && validate_decoded(input_bytes.iter().copied(), None) {
                    Ok(unsafe { Self::new_unchecked(input_bytes) })
                } else {
                    Err(InvalidPctString(input))
                }
            }
        }
    }

    /// Create a new percent-encoded string slice without checking for correct encoding.
    ///
    /// This is an unsafe function. The resulting string slice will have an undefined behaviour
    /// if the input slice is not percent-encoded.
    ///
    /// # Safety
    ///
    /// The input `str` must be a valid percent-encoded string.
    pub unsafe fn new_unchecked<S: AsRef<[u8]> + ?Sized>(input: &S) -> &PctStr {
        unsafe { core::mem::transmute::<&[u8], &PctStr>(input.as_ref()) }
    }

    /// Checks that the given bytes form a valid percent-encoded string:
    ///
    /// * every `%` starts an escape, `%` followed by two hex digits;
    /// * the bytes as given are UTF-8;
    /// * the bytes they decode to are UTF-8 too, as `core::str::from_utf8`
    ///   defines it: no overlong forms, surrogates or code points past
    ///   U+10FFFF.
    ///
    /// Nothing else is checked: characters a URI component would need
    /// encoded, such as a space or `#`, are accepted as they are. And it is
    /// stricter than RFC 3986, whose escapes may carry any octet. To
    /// normalize URI or IRI components holding such escapes (`%FF`), use the
    /// [`rfc3986`](crate::rfc3986) module, which looks at syntax only.
    pub fn validate(input: impl Iterator<Item = u8>) -> bool {
        let mut raw = Utf8Stream::new();
        validate_decoded(input, Some(&mut raw)) && raw.finish()
    }

    /// Length of the decoded string (character count).
    ///
    /// Computed in linear time.
    /// This is different from the byte length, which can be retrieved using
    /// `value.as_bytes().len()`.
    #[inline]
    pub fn len(&self) -> usize {
        self.bytes().filter(|b| (b & 0xC0) != 0x80).count()
    }

    /// Checks if the string is empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Returns the underlying percent-encoding bytes.
    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Get the underlying percent-encoded string slice.
    #[inline]
    pub fn as_str(&self) -> &str {
        unsafe {
            // SAFETY: the data has be validated, and all percent-encoded
            //         strings are valid UTF-8 strings.
            core::str::from_utf8_unchecked(&self.0)
        }
    }

    /// Iterate over the encoded characters of the string.
    #[inline]
    pub fn chars(&self) -> Chars<'_> {
        Chars::new(self.bytes())
    }

    /// Iterate over the encoded bytes of the string.
    #[inline]
    pub fn bytes(&self) -> Bytes<'_> {
        Bytes(self.0.iter())
    }

    /// Iterate over bytes in RFC 3986 §6.2.2.2 normalized form:
    /// percent-encoded *unreserved* octets are decoded in place, all other
    /// `%XX` triples stay encoded with uppercase hex digits.
    #[inline]
    pub fn bytes_rfc3986(&self) -> Rfc3986Bytes<'_> {
        Rfc3986Bytes::new(&self.0)
    }

    /// RFC 3986 §6.2.2.2 equality: two strings compare equal iff their
    /// `bytes_rfc3986` streams are byte-identical. Unlike [`PartialEq`],
    /// pct-encoded *reserved* octets stay encoded (so `"%2F"` ≠ `"/"`).
    pub fn eq_rfc3986(&self, other: &PctStr) -> bool {
        if self.0 == other.0 {
            return true;
        }
        self.bytes_rfc3986().eq(other.bytes_rfc3986())
    }

    /// RFC 3986 §6.2.2.2 ordering. See [`PctStr::eq_rfc3986`].
    pub fn cmp_rfc3986(&self, other: &PctStr) -> Ordering {
        self.bytes_rfc3986().cmp(other.bytes_rfc3986())
    }

    /// RFC 3986 §6.2.2.2 hash, consistent with [`PctStr::eq_rfc3986`]: it
    /// hashes the `bytes_rfc3986` stream, so strings that compare equal hash
    /// alike under any [`Hasher`].
    pub fn hash_rfc3986<H: Hasher>(&self, hasher: &mut H) {
        let mut out = ChunkedWriter::new(hasher);
        for_each_escape(&self.0, &mut out, |hi, lo, out| {
            // PctStr invariant: two hex digits follow every `%`.
            let escape = normalize_escape(hi, lo);
            debug_assert!(escape.is_some());
            match escape {
                Some(Chunk::Decoded(byte)) => out.push(byte),
                Some(escape) => out.write(escape.as_bytes()),
                None => {}
            }
        });
        out.finish();
    }

    /// Decoding.
    ///
    /// Return the string with the percent-encoded characters decoded.
    #[cfg(feature = "std")]
    pub fn decode(&self) -> String {
        let bytes: &[u8] = &self.0;
        if find_percent(bytes).is_none() {
            return self.as_str().to_owned();
        }
        let mut out = Vec::with_capacity(bytes.len());

        #[cfg(feature = "memchr")]
        {
            let mut prev = 0usize;
            for pct in memchr::memchr_iter(b'%', bytes) {
                // SAFETY-ish: PctStr invariant guarantees %XX with valid hex.
                out.extend_from_slice(&bytes[prev..pct]);
                let a = crate::util::HEX_VAL[bytes[pct + 1] as usize];
                let b = crate::util::HEX_VAL[bytes[pct + 2] as usize];
                debug_assert!(a != 0xFF && b != 0xFF);
                out.push((a << 4) | b);
                prev = pct + 3;
            }
            out.extend_from_slice(&bytes[prev..]);
        }
        #[cfg(not(feature = "memchr"))]
        {
            for b in self.bytes() {
                out.push(b);
            }
        }

        unsafe {
            // SAFETY: decoded bytes form valid UTF-8 because `validate` passed.
            String::from_utf8_unchecked(out)
        }
    }
}

/// Checks that `input` holds only well-formed escapes and decodes to UTF-8,
/// given that the input bytes themselves are UTF-8. With `raw`, that premise
/// is checked here too, by feeding it every input byte.
///
/// Since `%` is ASCII, UTF-8 input splits around its escapes into literal runs
/// of whole characters. A character can therefore not straddle an escape and
/// a literal byte, and the decoding is UTF-8 exactly when every maximal run of
/// consecutive escapes decodes to UTF-8 on its own. Literal bytes are never
/// decoded or checked a second time.
fn validate_decoded(mut input: impl Iterator<Item = u8>, mut raw: Option<&mut Utf8Stream>) -> bool {
    let mut escapes = Utf8Stream::new();
    while let Some(byte) = input.next() {
        if let Some(raw) = raw.as_deref_mut() {
            // Hex digits are ASCII, so feeding only the literal bytes and the
            // `%`s gives the raw stream the same verdict.
            if !raw.push(byte) {
                return false;
            }
        }
        if byte != b'%' {
            if !escapes.end_run() {
                return false;
            }
            continue;
        }
        let (Some(hi), Some(lo)) = (input.next(), input.next()) else {
            return false;
        };
        let (h, l) = (HEX_VAL[hi as usize], HEX_VAL[lo as usize]);
        if h | l == 0xFF || !escapes.push((h << 4) | l) {
            return false;
        }
    }
    escapes.end_run()
}

/// Bytes buffered by [`Utf8Stream`] before each check.
const UTF8_CHUNK: usize = 128;

/// Checks a byte stream fed one byte at a time for UTF-8, with the verdict
/// `core::str::from_utf8` would give on the whole stream (or on each run, see
/// [`Utf8Stream::end_run`]).
///
/// Bytes are checked in chunks. A character cut off at the end of a chunk is
/// carried over to the next one, which is safe because `from_utf8` reports an
/// incomplete tail (`error_len() == None`) separately from an invalid byte.
struct Utf8Stream {
    buf: [u8; UTF8_CHUNK],
    len: usize,
}

impl Utf8Stream {
    #[inline]
    fn new() -> Self {
        Self { buf: [0; UTF8_CHUNK], len: 0 }
    }

    /// Adds `byte`. Returns `false` once the stream is known to be invalid.
    #[inline]
    fn push(&mut self, byte: u8) -> bool {
        self.buf[self.len] = byte;
        self.len += 1;
        self.len < UTF8_CHUNK || self.check_chunk()
    }

    #[cold]
    fn check_chunk(&mut self) -> bool {
        match core::str::from_utf8(&self.buf[..self.len]) {
            Ok(_) => {
                self.len = 0;
                true
            }
            Err(e) if e.error_len().is_none() => {
                // At most three bytes of an unfinished character remain.
                let start = e.valid_up_to();
                self.buf.copy_within(start..self.len, 0);
                self.len -= start;
                true
            }
            Err(_) => false,
        }
    }

    /// Whether everything pushed since the last call is UTF-8. Starts over
    /// afterwards.
    #[inline]
    fn end_run(&mut self) -> bool {
        if self.len == 0 {
            return true;
        }
        let ok = core::str::from_utf8(&self.buf[..self.len]).is_ok();
        self.len = 0;
        ok
    }

    /// Whether the whole stream is UTF-8.
    #[inline]
    fn finish(mut self) -> bool {
        self.end_run()
    }
}

/// Outcome of [`validate_fast`].
pub(crate) enum FastCheck {
    /// Triplets valid and decoded output is pure ASCII → UTF-8 valid by construction.
    Valid,
    /// Triplet was malformed (incomplete or bad hex).
    Invalid,
    /// Triplets well-formed but some non-ASCII byte is present in input or
    /// decoded output — caller must run the full UTF-8 validator.
    NeedsFullCheck,
}

/// Walk a byte slice, verify every `%XX` triplet has valid hex, and track
/// whether any non-ASCII byte appears in the input or in decoded triplet
/// values. When everything stays ASCII, the decoded output is trivially
/// UTF-8; otherwise the caller runs the full UTF-8 validator.
#[inline]
pub(crate) fn validate_fast(bytes: &[u8]) -> FastCheck {
    use crate::util::HEX_VAL;
    let n = bytes.len();
    let mut had_non_ascii: u8 = 0;

    #[cfg(feature = "memchr")]
    {
        let mut last = 0usize;
        for pct in memchr::memchr_iter(b'%', bytes) {
            // Scan the plain run before this '%' for non-ASCII.
            for &b in &bytes[last..pct] {
                had_non_ascii |= b & 0x80;
            }
            if pct + 2 >= n {
                return FastCheck::Invalid;
            }
            let a = HEX_VAL[bytes[pct + 1] as usize];
            let c = HEX_VAL[bytes[pct + 2] as usize];
            if a | c == 0xFF {
                return FastCheck::Invalid;
            }
            had_non_ascii |= ((a << 4) | c) & 0x80;
            last = pct + 3;
        }
        for &b in &bytes[last..] {
            had_non_ascii |= b & 0x80;
        }
    }
    #[cfg(not(feature = "memchr"))]
    {
        let mut i = 0usize;
        while i < n {
            let b = bytes[i];
            if b == b'%' {
                if i + 2 >= n {
                    return FastCheck::Invalid;
                }
                let a = HEX_VAL[bytes[i + 1] as usize];
                let c = HEX_VAL[bytes[i + 2] as usize];
                if a | c == 0xFF {
                    return FastCheck::Invalid;
                }
                had_non_ascii |= ((a << 4) | c) & 0x80;
                i += 3;
            } else {
                had_non_ascii |= b & 0x80;
                i += 1;
            }
        }
    }

    if had_non_ascii == 0 { FastCheck::Valid } else { FastCheck::NeedsFullCheck }
}

impl PartialEq for PctStr {
    #[inline]
    fn eq(&self, other: &PctStr) -> bool {
        if self.0 == other.0 {
            return true;
        }
        self.bytes().eq(other.bytes())
    }
}

impl Eq for PctStr {}

impl PartialEq<str> for PctStr {
    #[inline]
    fn eq(&self, other: &str) -> bool {
        self.bytes().eq(other.as_bytes().iter().copied())
    }
}

#[cfg(feature = "std")]
impl PartialEq<PctString> for PctStr {
    #[inline]
    fn eq(&self, other: &PctString) -> bool {
        self == other.as_pct_str()
    }
}

impl PartialOrd for PctStr {
    fn partial_cmp(&self, other: &PctStr) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for PctStr {
    fn cmp(&self, other: &PctStr) -> Ordering {
        self.bytes().cmp(other.bytes())
    }
}

#[cfg(feature = "std")]
impl PartialOrd<PctString> for PctStr {
    fn partial_cmp(&self, other: &PctString) -> Option<Ordering> {
        self.partial_cmp(other.as_pct_str())
    }
}

impl Hash for PctStr {
    #[inline]
    /// Hashes the decoded bytes, consistent with `PartialEq`, so strings
    /// that compare equal hash alike under any [`Hasher`].
    fn hash<H: Hasher>(&self, hasher: &mut H) {
        let mut out = ChunkedWriter::new(hasher);
        for_each_escape(&self.0, &mut out, |hi, lo, out| {
            // PctStr invariant: two hex digits follow every `%`.
            let (a, b) = (HEX_VAL[hi as usize], HEX_VAL[lo as usize]);
            debug_assert!(a != 0xFF && b != 0xFF);
            out.push((a << 4) | b);
        });
        out.finish();
    }
}

impl Display for PctStr {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        fmt::Display::fmt(self.as_str(), f)
    }
}

impl Debug for PctStr {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        Debug::fmt(self.as_str(), f)
    }
}

#[cfg(feature = "std")]
impl ToOwned for PctStr {
    type Owned = PctString;

    fn to_owned(&self) -> Self::Owned {
        unsafe { PctString::new_unchecked(self.0.to_owned()) }
    }
}

impl AsRef<str> for PctStr {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<[u8]> for PctStr {
    fn as_ref(&self) -> &[u8] {
        self.as_bytes()
    }
}

/// Bytes iterator.
///
/// Iterates over the decoded bytes of a percent-encoded string.
pub struct Bytes<'a>(core::slice::Iter<'a, u8>);

impl<'a> Iterator for Bytes<'a> {
    type Item = u8;

    fn next(&mut self) -> Option<u8> {
        if let Some(next) = self.0.next().copied() {
            match next {
                b'%' => {
                    let a = self.0.next().copied().unwrap();
                    let b = self.0.next().copied().unwrap();
                    let ah = HEX_VAL[a as usize];
                    let bh = HEX_VAL[b as usize];
                    debug_assert!(ah != 0xFF && bh != 0xFF, "PctStr invariant: valid hex");
                    Some((ah << 4) | bh)
                }
                _ => Some(next),
            }
        } else {
            None
        }
    }
}

impl<'a> core::iter::FusedIterator for Bytes<'a> {}

/// Characters iterator.
///
/// Iterates over the decoded characters of a percent-encoded string.
pub struct Chars<'a> {
    inner: utf8_decode::Decoder<Bytes<'a>>,
}

impl<'a> Chars<'a> {
    fn new(bytes: Bytes<'a>) -> Self {
        Self {
            inner: utf8_decode::Decoder::new(bytes),
        }
    }
}

impl<'a> Iterator for Chars<'a> {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        // Safe as PctStr guarantees a valid byte sequence
        self.inner.next().map(|x| x.unwrap())
    }
}

impl<'a> core::iter::FusedIterator for Chars<'a> {}

/// RFC 3986 §6.2.2.2 normalized byte iterator.
///
/// Yields the bytes of the underlying string after decoding only those
/// `%XX` triples whose value is an *unreserved* octet. Reserved triples
/// stay as `%` + two uppercase hex digits.
pub struct Rfc3986Bytes<'a> {
    iter: core::slice::Iter<'a, u8>,
    pending: [u8; 2],
    pending_len: u8,
    pending_pos: u8,
}

impl<'a> Rfc3986Bytes<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            iter: bytes.iter(),
            pending: [0; 2],
            pending_len: 0,
            pending_pos: 0,
        }
    }
}

impl<'a> Iterator for Rfc3986Bytes<'a> {
    type Item = u8;

    fn next(&mut self) -> Option<u8> {
        if self.pending_pos < self.pending_len {
            let b = self.pending[self.pending_pos as usize];
            self.pending_pos += 1;
            return Some(b);
        }
        let b = *self.iter.next()?;
        if b == b'%' {
            // PctStr invariant: two hex digits follow every `%`.
            let h1 = *self.iter.next().unwrap();
            let h2 = *self.iter.next().unwrap();
            match normalize_escape(h1, h2) {
                Some(Chunk::Decoded(decoded)) => return Some(decoded),
                Some(Chunk::Encoded([_, h1, h2])) => {
                    self.pending = [h1, h2];
                    self.pending_len = 2;
                    self.pending_pos = 0;
                }
                _ => debug_assert!(false, "PctStr holds an invalid escape"),
            }
            return Some(b'%');
        }
        Some(b)
    }
}

impl<'a> core::iter::FusedIterator for Rfc3986Bytes<'a> {}

/// Writes the bytes of `bytes` outside its escapes to `out`, and hands each
/// escape's two hex digits to `escape`.
#[inline]
fn for_each_escape<H: Hasher>(bytes: &[u8], out: &mut ChunkedWriter<'_, H>, mut escape: impl FnMut(u8, u8, &mut ChunkedWriter<'_, H>)) {
    if out.len == 0 && find_percent(bytes).is_none() {
        // Nothing to decode: hand the input over in the chunks the buffer
        // would have produced, without copying it.
        for chunk in bytes.chunks(HASH_CHUNK) {
            out.hasher.write(chunk);
        }
        return;
    }
    let mut rest = bytes;
    while let Some(i) = find_percent(rest) {
        out.write(&rest[..i]);
        match rest.get(i + 1..i + 3) {
            Some(&[hi, lo]) => {
                escape(hi, lo, out);
                rest = &rest[i + 3..];
            }
            _ => {
                // Unreachable for a valid `PctStr`; stay total regardless.
                out.write(&rest[i..]);
                rest = &[];
            }
        }
    }
    out.write(rest);
}

/// Feeds a hasher a byte stream in fixed-size chunks.
///
/// `Hasher::write` is not required to be streaming: hashers such as `FxHasher`
/// mix each call separately, so `write(b"ab")` and `write(b"a"); write(b"b")`
/// differ. Values that compare equal must reach the hasher as identical calls.
/// The chunk boundaries here depend only on the position in the stream, never
/// on where the input's escapes happened to fall.
struct ChunkedWriter<'a, H> {
    hasher: &'a mut H,
    buf: [u8; HASH_CHUNK],
    len: usize,
}

const HASH_CHUNK: usize = 128;

impl<'a, H: Hasher> ChunkedWriter<'a, H> {
    #[inline]
    fn new(hasher: &'a mut H) -> Self {
        Self {
            hasher,
            buf: [0; HASH_CHUNK],
            len: 0,
        }
    }

    #[inline]
    fn write(&mut self, mut bytes: &[u8]) {
        // Short runs, typical between dense escapes, are cheaper pushed one
        // byte at a time than through a variable-length `memcpy`.
        if bytes.len() <= 8 {
            for &byte in bytes {
                self.push(byte);
            }
            return;
        }
        if self.len > 0 {
            let n = (HASH_CHUNK - self.len).min(bytes.len());
            self.buf[self.len..self.len + n].copy_from_slice(&bytes[..n]);
            self.len += n;
            bytes = &bytes[n..];
            if self.len < HASH_CHUNK {
                return;
            }
            self.hasher.write(&self.buf);
            self.len = 0;
        }
        // The buffer is empty here: whole chunks go straight from the input,
        // making the same calls the buffer would.
        let mut whole = bytes.chunks_exact(HASH_CHUNK);
        for chunk in &mut whole {
            self.hasher.write(chunk);
        }
        let tail = whole.remainder();
        self.buf[..tail.len()].copy_from_slice(tail);
        self.len = tail.len();
    }

    #[inline]
    fn push(&mut self, byte: u8) {
        self.buf[self.len] = byte;
        self.len += 1;
        if self.len == HASH_CHUNK {
            self.hasher.write(&self.buf);
            self.len = 0;
        }
    }

    #[inline]
    fn finish(self) {
        if self.len > 0 {
            self.hasher.write(&self.buf[..self.len]);
        }
        // Same terminator as `str`'s `Hash`, so a string hashed as part of a
        // larger value is prefix-free: `("ab", "c")` and `("a", "bc")` differ.
        self.hasher.write_u8(0xFF);
    }
}

#[cfg(test)]
mod rfc3986_tests {
    use super::*;
    use std::collections::hash_map::DefaultHasher;

    fn h_rfc(s: &str) -> u64 {
        let ps = PctStr::new(s).unwrap();
        let mut h = DefaultHasher::new();
        ps.hash_rfc3986(&mut h);
        h.finish()
    }

    #[test]
    fn unreserved_decoded_eq() {
        let a = PctStr::new("%7Eb").unwrap();
        let b = PctStr::new("~b").unwrap();
        assert!(a.eq_rfc3986(b));
    }

    #[test]
    fn reserved_stays_encoded_ne() {
        let a = PctStr::new("%2Fb").unwrap();
        let b = PctStr::new("/b").unwrap();
        assert!(!a.eq_rfc3986(b));
        assert!(a == b); // full-decode PartialEq says equal
    }

    #[test]
    fn hex_case_insensitive() {
        let a = PctStr::new("%2f").unwrap();
        let b = PctStr::new("%2F").unwrap();
        assert!(a.eq_rfc3986(b));
        assert_eq!(h_rfc("%2f"), h_rfc("%2F"));
    }

    #[test]
    fn ord_consistent() {
        let a = PctStr::new("a").unwrap();
        let b = PctStr::new("%62").unwrap(); // %62 = 'b'
        assert_eq!(a.cmp_rfc3986(b), core::cmp::Ordering::Less);
    }

    /// Mixes every `write` call separately, as `FxHasher` does.
    #[derive(Default)]
    struct CallSensitive(u64);

    impl Hasher for CallSensitive {
        fn finish(&self) -> u64 {
            self.0
        }

        fn write(&mut self, bytes: &[u8]) {
            let mut call = DefaultHasher::new();
            call.write(bytes);
            self.0 = self.0.rotate_left(5) ^ call.finish();
        }
    }

    fn call_sensitive(s: &str, rfc3986: bool) -> u64 {
        let ps = PctStr::new(s).unwrap();
        let mut h = CallSensitive::default();
        if rfc3986 {
            ps.hash_rfc3986(&mut h);
        } else {
            ps.hash(&mut h);
        }
        h.finish()
    }

    #[test]
    fn equal_values_reach_the_hasher_alike() {
        let long = "x".repeat(300);
        let pairs = [
            ("a%7Eb".to_owned(), "a~b".to_owned()),
            ("%2fb".to_owned(), "%2Fb".to_owned()),
            (format!("{long}%7E{long}"), format!("{long}~{long}")),
            (format!("{}%7E", "y".repeat(127)), format!("{}~", "y".repeat(127))),
        ];
        for (x, y) in &pairs {
            assert!(PctStr::new(x).unwrap().eq_rfc3986(PctStr::new(y).unwrap()));
            assert_eq!(call_sensitive(x, true), call_sensitive(y, true), "hash_rfc3986 {x:?} {y:?}");
        }
        for (x, y) in [("%41b", "Ab"), ("a%2Fb", "a/b"), ("%e2%82%acx", "€x")] {
            assert_eq!(PctStr::new(x).unwrap(), PctStr::new(y).unwrap());
            assert_eq!(call_sensitive(x, false), call_sensitive(y, false), "Hash {x:?} {y:?}");
        }
    }

    #[test]
    fn hash_is_prefix_free() {
        fn h<T: Hash>(v: T) -> u64 {
            let mut h = DefaultHasher::new();
            v.hash(&mut h);
            h.finish()
        }
        fn p(s: &str) -> &PctStr {
            PctStr::new(s).unwrap()
        }
        assert_ne!(h((p("ab"), p("c"))), h((p("a"), p("bc"))));
        assert_ne!(h((p(""), p("a"))), h((p("a"), p(""))));
        let rfc = |a: &str, b: &str| {
            let mut h = DefaultHasher::new();
            p(a).hash_rfc3986(&mut h);
            p(b).hash_rfc3986(&mut h);
            h.finish()
        };
        assert_ne!(rfc("ab", "c"), rfc("a", "bc"));
    }

    #[test]
    fn hash_matches_eq() {
        let pairs: &[(&str, &str)] = &[("%7Eb", "~b"), ("%2f", "%2F"), ("abc", "abc"), ("%2Fb", "%2fb")];
        for (x, y) in pairs {
            let a = PctStr::new(x).unwrap();
            let b = PctStr::new(y).unwrap();
            if a.eq_rfc3986(b) {
                assert_eq!(h_rfc(x), h_rfc(y), "hash mismatch for eq pair {x:?} {y:?}");
            }
        }
    }
}

#[cfg(test)]
mod fast_check_tests {
    use super::{FastCheck, PctStr, validate_fast};

    /// Cross-check `validate_fast` (plus fallback) against `validate` over a
    /// pseudo-random input population.
    #[test]
    fn fast_vs_full() {
        // Small deterministic LCG for repeatable "random" bytes.
        let mut state: u32 = 0xdead_beef;
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as u8
        };

        for _ in 0..512 {
            let len = (next() as usize) % 128;
            let mut buf = Vec::with_capacity(len);
            for _ in 0..len {
                let r = next();
                // Bias towards '%' so we hit percent paths often.
                buf.push(if r < 64 { b'%' } else { r });
            }

            let fast = match validate_fast(&buf) {
                FastCheck::Valid => true,
                FastCheck::Invalid => false,
                FastCheck::NeedsFullCheck => PctStr::validate(buf.iter().copied()),
            };
            let full = PctStr::validate(buf.iter().copied());
            assert_eq!(fast, full, "mismatch for {:?}", buf);
        }
    }

    /// The definition `validate` implements, spelled out with `std`: every
    /// `%` starts an escape, and both the input and its decoding are UTF-8.
    fn reference(input: &[u8]) -> bool {
        let mut decoded = Vec::new();
        let mut i = 0;
        while i < input.len() {
            if input[i] == b'%' {
                let Some(hex) = input.get(i + 1..i + 3) else { return false };
                let Some(byte) = std::str::from_utf8(hex).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) else {
                    return false;
                };
                if !hex.iter().all(u8::is_ascii_hexdigit) {
                    return false;
                }
                decoded.push(byte);
                i += 3;
            } else {
                decoded.push(input[i]);
                i += 1;
            }
        }
        std::str::from_utf8(input).is_ok() && std::str::from_utf8(&decoded).is_ok()
    }

    fn accepted(input: &[u8]) -> bool {
        let by_new = PctStr::new(input).is_ok();
        assert_eq!(by_new, PctStr::validate(input.iter().copied()), "new and validate disagree on {input:?}");
        assert_eq!(
            by_new,
            crate::PctString::new(input.to_vec()).is_ok(),
            "PctStr and PctString disagree on {input:?}"
        );
        by_new
    }

    #[test]
    fn raw_bytes_must_be_utf8() {
        for input in [&b"\xC3%A9"[..], b"%C3\xA9", b"\xFF%20", b"%20\x80"] {
            assert!(!accepted(input), "{input:?}");
        }
        assert!(accepted("é%20€".as_bytes()));
    }

    #[test]
    fn decoded_bytes_must_be_utf8() {
        // Overlong forms, surrogates, past U+10FFFF, stray continuation, truncated.
        for input in [
            "%C0%80",
            "%C1%BF",
            "%E0%80%80",
            "%E0%9F%BF",
            "%F0%80%80%80",
            "%F0%8F%BF%BF",
            "%ED%A0%80",
            "%F4%90%80%80",
            "%80",
            "%C3",
            "%E2%82",
        ] {
            assert!(!accepted(input.as_bytes()), "{input}");
        }
        for input in ["%C3%A9", "%E2%82%AC", "%F0%9F%A6%80", "%EF%BF%BF", "%F4%8F%BF%BF", "%C3%A9%E2%82%ACx"] {
            assert!(accepted(input.as_bytes()), "{input}");
        }
    }

    /// Characters cut by the 128-byte chunk boundary, in either stream.
    #[test]
    fn characters_across_chunk_boundaries() {
        for pad in 120..136 {
            let a = "a".repeat(pad);
            assert!(accepted(format!("{a}%F0%9F%A6%80").as_bytes()), "decoded, pad {pad}");
            assert!(accepted(format!("{a}🦀%20").as_bytes()), "raw, pad {pad}");
            assert!(!accepted(format!("{a}%F0%80%80%80").as_bytes()), "overlong, pad {pad}");
        }
    }

    #[test]
    fn agrees_with_reference() {
        let mut state: u32 = 0x1234_5678;
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as u8
        };
        // Bytes drawn from a pool rich in `%`, hex digits and UTF-8 lead and
        // continuation bytes, so that both checks are exercised.
        const POOL: &[u8] = b"%%%%0123456789abcdefABCDEFxyz\x80\xA0\xBF\xC0\xC2\xC3\xE0\xE2\xED\xF0\xF4\xFF";
        for _ in 0..20_000 {
            let len = (next() as usize) % 300;
            let input: Vec<u8> = (0..len).map(|_| POOL[next() as usize % POOL.len()]).collect();
            assert_eq!(accepted(&input), reference(&input), "{input:?}");
        }
    }
}
