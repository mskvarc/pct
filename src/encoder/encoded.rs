//! The output of an [`Encoder`], produced lazily so that encoding never allocates unless the caller asks for a string.

use crate::{
    BufferTooSmall,
    Encoder,
    Percent,
    Space,
    encoder::output::Counter,
    hex,
    scan::{self, AsciiBits, Escapes, HighBytes, NoRoom, ScanClass, SliceSink, Spelling, copy_into},
    utf8::char_at,
};
#[cfg(feature = "alloc")]
use alloc::{borrow::Cow, string::String};
use core::{
    convert::Infallible,
    fmt::{self, Write},
    iter::FusedIterator,
    mem,
    str,
};

/// What an [`Encoded`] reads.
#[derive(Clone, Copy, Debug)]
enum Input<'a> {
    /// UTF-8 text, whose non-ASCII characters the set's policy may keep.
    Text(&'a str),
    /// Octets, whose non-ASCII bytes are always escaped.
    Octets(&'a [u8]),
}

impl<'a> Input<'a> {
    /// The input as bytes.
    #[inline]
    const fn bytes(self) -> &'a [u8] {
        match self {
            Input::Text(text) => text.as_bytes(),
            Input::Octets(octets) => octets,
        }
    }

    /// The input from `start` to `end` as text: whole characters of text, or ASCII octets.
    #[inline]
    fn piece(self, start: usize, end: usize) -> Option<&'a str> {
        match self {
            Input::Text(text) => text.get(start..end),
            Input::Octets(octets) => str::from_utf8(octets.get(start..end)?).ok(),
        }
    }

    /// The bytes of the input that stay as they are under `encoder`: the encoder's class, and no non-ASCII byte of
    /// octets.
    #[inline]
    const fn class(self, encoder: &Encoder) -> ScanClass {
        match self {
            Input::Text(_) => encoder.scan(),
            Input::Octets(_) => encoder.scan().with_high(HighBytes::Stop),
        }
    }
}

/// Encoded text from [`Encoder::encode`] or [`Encoder::encode_bytes`], produced lazily.
///
/// As an iterator it yields the pieces of the output in order: runs of characters that stay, borrowed from the input,
/// and escapes, borrowed from a static table. As [`Display`](fmt::Display) it writes the output in batches of up to
/// 256 bytes, so a stretch of short runs and escapes costs one write per batch. Every method answers for the rest of
/// the output, after the pieces the iterator has given.
#[derive(Clone, Debug)]
pub struct Encoded<'a> {
    /// What is encoded.
    input: Input<'a>,
    /// Where the next piece starts.
    position: usize,
    /// How to encode.
    encoder: Encoder,
}

/// The rest of an input whose scan settles how the whole output is made.
enum Scanned<'a> {
    /// Nothing to escape: the rest as it is.
    Plain(&'a str),
    /// Input shorter than [`scan::SMALL`] bytes that is escaped whole, with what its scan found.
    Short {
        /// The input.
        rest: &'a [u8],
        /// What [`scan::stops_small`] gave for it, not 0.
        stops: u64,
        /// The ASCII bytes that stay.
        ascii: AsciiBits,
        /// How to escape the others.
        spelling: Spelling,
    },
}

#[cfg(feature = "alloc")]
#[expect(clippy::inline_always, reason = "the class and the spelling must stay constants where the encoder is one")]
impl<'a> Scanned<'a> {
    /// The output, borrowed when it is the input.
    #[inline(always)]
    fn into_cow(self) -> Cow<'a, str> {
        match self {
            Scanned::Plain(all) => Cow::Borrowed(all),
            Scanned::Short { rest, stops, ascii, spelling } => Cow::Owned(scan::escape_to_string(rest, stops, ascii, spelling)),
        }
    }

    /// The output as a string: [`into_cow`](Scanned::into_cow), whose answer would be unpacked again.
    #[inline(always)]
    fn into_string(self) -> String {
        match self {
            Scanned::Plain(all) => String::from(all),
            Scanned::Short { rest, stops, ascii, spelling } => scan::escape_to_string(rest, stops, ascii, spelling),
        }
    }
}

#[expect(clippy::inline_always, reason = "as for the answers that need an allocator")]
impl Scanned<'_> {
    /// Writes the output to `sink`.
    #[inline(always)]
    fn put<S: Sink>(self, sink: &mut S) -> Result<(), S::Full> {
        match self {
            Scanned::Plain("") => Ok(()),
            Scanned::Plain(all) => sink.text(all),
            Scanned::Short { rest, stops, ascii, spelling } => put_escaped(sink, rest, stops, ascii, spelling),
        }
    }
}

/// Escapes `rest`, shorter than [`scan::SMALL`] bytes, of which [`scan::stops_small`] gave `stops`, as `ascii` and
/// `spelling` say, and writes the output to `sink`, out of line, so that text without an escape keeps its caller small.
#[inline(never)]
fn put_escaped<S: Sink>(sink: &mut S, rest: &[u8], stops: u64, ascii: AsciiBits, spelling: Spelling) -> Result<(), S::Full> {
    scan::by_sixteens!(rest.len(), |N| put_sixteens::<S, N, { scan::room_for(N) }>(sink, rest, stops, ascii, spelling))
}

/// [`put_escaped`] of input that fills `N` sixteens: into the sink itself when it is a slice with the `ROOM` for all
/// that a kernel stores, and otherwise through a buffer of that size in one piece.
#[inline]
fn put_sixteens<S: Sink, const N: usize, const ROOM: usize>(
    sink: &mut S,
    rest: &[u8],
    stops: u64,
    ascii: AsciiBits,
    spelling: Spelling,
) -> Result<(), S::Full> {
    if S::DIRECT
        && let Some(room) = sink.room().first_chunk_mut::<ROOM>()
    {
        let len = scan::escape_small::<N, ROOM>(rest, stops, ascii, spelling, room);
        sink.advance(len);
        return Ok(());
    }
    let mut out = [0u8; ROOM];
    let len = scan::escape_small::<N, ROOM>(rest, stops, ascii, spelling, &mut out);
    let output = out.get(..len).unwrap_or_default();
    // The output of a class that stops at every non-ASCII byte is ASCII, as a batch of it is (`Batched::new`).
    if spelling.high == HighBytes::Stop {
        sink.put_ascii(output)
    } else {
        sink.put(output)
    }
}

impl<'a> Encoded<'a> {
    /// The encoding of the text `text`.
    #[inline]
    pub(crate) const fn text(text: &'a str, encoder: Encoder) -> Encoded<'a> {
        Encoded {
            input: Input::Text(text),
            position: 0,
            encoder,
        }
    }

    /// The encoding of the octets `octets`.
    #[inline]
    pub(crate) const fn octets(octets: &'a [u8], encoder: Encoder) -> Encoded<'a> {
        Encoded {
            input: Input::Octets(octets),
            position: 0,
            encoder,
        }
    }

    /// The rest of the output as one string, borrowing the input when nothing in it needed escaping.
    ///
    /// ```
    /// use std::borrow::Cow;
    ///
    /// let segment = pct::rfc3986::SEGMENT.encoder();
    /// assert!(matches!(
    ///     segment.encode("plain").into_cow(),
    ///     Cow::Borrowed("plain")
    /// ));
    /// assert_eq!(segment.encode("a b").into_cow(), "a%20b");
    /// ```
    #[cfg(feature = "alloc")]
    #[must_use]
    #[expect(
        clippy::inline_always,
        reason = "inlined with the check of text that needs no escape and the short escaping under it, as `write_pieces` is, so that a constant encoder's class stays a constant where it is called"
    )]
    #[inline(always)]
    pub fn into_cow(self) -> Cow<'a, str> {
        // The fields go apart, so that a constant encoder is only read here and takes no place in memory.
        let Encoded { input, position, encoder } = self;
        if let Some(short) = Encoded::scan_short(input, position, &encoder) {
            return short.into_cow();
        }
        match Encoded::scan_rest(input, position, &encoder) {
            Ok(scanned) => scanned.into_cow(),
            // Put together again only here: an `Encoded` whose address goes to a call is stored whole before the first
            // byte is looked at.
            Err(run) => Encoded { input, position, encoder }.cow_escaped(run),
        }
    }

    /// The rest of the output as a `String`: the text that [`Display`](fmt::Display) writes, built by
    /// [`into_cow`](Encoded::into_cow) and not through a `Formatter` into a `String` that grows from empty.
    ///
    /// ```
    /// let encoded = pct::rfc3986::SEGMENT.encoder().encode("a b");
    /// assert_eq!(encoded.to_string(), "a%20b");
    /// assert_eq!(encoded.to_string(), format!("{encoded}"));
    /// ```
    #[cfg(feature = "alloc")]
    #[must_use]
    #[expect(
        clippy::inherent_to_string_shadow_display,
        reason = "the same text as `Display`, 1.3 to 2.6 times as fast below 64 bytes without the `Formatter`"
    )]
    #[expect(
        clippy::inline_always,
        reason = "inlined with `into_cow`, so that a constant encoder's class stays a constant where it is called"
    )]
    #[inline(always)]
    pub fn to_string(&self) -> String {
        if let Some(short) = Encoded::scan_short(self.input, self.position, &self.encoder) {
            return short.into_string();
        }
        match Encoded::scan_rest(self.input, self.position, &self.encoder) {
            Ok(scanned) => scanned.into_string(),
            Err(run) => self.clone().cow_escaped(run).into_owned(),
        }
    }

    /// The exact length of the rest of the output in bytes, or `usize::MAX` when it would not fit a `usize`: escaping
    /// can triple the input, which on a 32-bit target can pass `usize::MAX` from 1.4 GiB of input.
    ///
    /// ```
    /// let encoded = pct::whatwg::COMPONENT.encode("a b€");
    /// assert_eq!(encoded.encoded_len(), "a%20b%E2%82%AC".len());
    /// ```
    #[must_use]
    #[expect(
        clippy::inline_always,
        reason = "inlined up to the count, so that a constant encoder's class stays a constant where it is called"
    )]
    #[inline(always)]
    pub fn encoded_len(&self) -> usize {
        match self.escapes() {
            Some(escapes) => self.counted_len(&escapes),
            None => self.len_one_by_one(),
        }
    }

    /// [`encoded_len`](Encoded::encoded_len) of an encoder that the scanners cannot escape for, out of line.
    #[inline(never)]
    fn len_one_by_one(&self) -> usize {
        let mut counter = Counter(0);
        let Ok(()) = self.write_one_by_one(&mut counter);
        counter.0
    }

    /// Writes the rest of the output into `out` and returns its length.
    /// Bytes of `out` past that length may be overwritten as well, since the escaping kernels write whole chunks.
    ///
    /// ```
    /// let mut out = [0u8; 16];
    /// let len = pct::whatwg::COMPONENT
    ///     .encode("a b")
    ///     .encode_to_slice(&mut out)?;
    /// assert_eq!(&out[..len], b"a%20b");
    /// # Ok::<(), pct::BufferTooSmall>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`BufferTooSmall`] with the length needed when `out` is too short; what `out` then holds is unspecified.
    #[expect(
        clippy::inline_always,
        reason = "inlined with `write_pieces`, so that a constant encoder's class stays a constant where it is called"
    )]
    #[inline(always)]
    pub fn encode_to_slice(&self, out: &mut [u8]) -> Result<usize, BufferTooSmall> {
        // Inlined up to the first byte that does not stay, as `into_cow` is, so that a constant encoder's class is a
        // constant at the call site.
        match self.write_to_slice(out) {
            Some(len) => Ok(len),
            // A copy for the reason `write_pieces` gives.
            None => Err(self.clone().too_small()),
        }
    }

    /// The error of [`encode_to_slice`](Encoded::encode_to_slice).
    #[cold]
    #[inline(never)]
    fn too_small(&self) -> BufferTooSmall {
        BufferTooSmall::new(self.encoded_len())
    }

    /// [`into_cow`](Encoded::into_cow) once the class scan has stopped `run` bytes in, before the end: at an escape to
    /// write, or at a byte that the encoder's own rules may still keep.
    #[cfg(feature = "alloc")]
    #[inline(never)]
    fn cow_escaped(&self, run: usize) -> Cow<'a, str> {
        let Encoded { input, position, ref encoder } = *self;
        let escapes = self.escapes();
        if escapes.is_none() {
            let rest = input.bytes().get(position..).unwrap_or_default();
            if self.literal_run(rest, &input.class(encoder)) == rest.len()
                && let Some(all) = input.piece(position, input.bytes().len())
            {
                return Cow::Borrowed(all);
            }
        }
        // An empty string allocates at its first write, which is the whole output when it fits one batch, and so gets
        // the exact length.
        let mut out = String::new();
        let Ok(()) = self.write_rest(&mut out, escapes.as_ref(), run);
        Cow::Owned(out)
    }

    /// The scan of the rest of `input` from `position` under `encoder` when it is short and every byte is decided alone,
    /// which settles the output of most input, and `None` for any other.
    ///
    /// Every method that gives the whole output starts with it and goes on with [`scan_rest`](Encoded::scan_rest). Both
    /// are inlined there, so that text needing no escape costs the caller one scan, and the class and the spelling of an
    /// encoder that is a constant there stay constants in registers.
    #[expect(clippy::inline_always, reason = "see above")]
    #[inline(always)]
    fn scan_short(input: Input<'a>, position: usize, encoder: &Encoder) -> Option<Scanned<'a>> {
        let bytes = input.bytes();
        let rest = bytes.get(position..).unwrap_or_default();
        if rest.len() >= scan::SMALL || Encoded::looks_around(encoder) {
            return None;
        }
        let (ascii, spelling) = Encoded::by_byte(input, encoder);
        match scan::stops_small(rest, ascii, spelling.high) {
            0 => input.piece(position, bytes.len()).map(Scanned::Plain),
            stops => Some(Scanned::Short { rest, stops, ascii, spelling }),
        }
    }

    /// The scan of the input that [`scan_short`](Encoded::scan_short) leaves. The error is for input that takes the
    /// general path: the length of the run at its start that stays as it is.
    #[expect(clippy::inline_always, reason = "as for `scan_short`")]
    #[inline(always)]
    fn scan_rest(input: Input<'a>, position: usize, encoder: &Encoder) -> Result<Scanned<'a>, usize> {
        let bytes = input.bytes();
        let rest = bytes.get(position..).unwrap_or_default();
        let run = scan::find_stop(rest, &input.class(encoder));
        if run == rest.len()
            && let Some(all) = input.piece(position, bytes.len())
        {
            return Ok(Scanned::Plain(all));
        }
        // Short input of an encoder that looks around a byte, which plain text answers for with no such look.
        if rest.len() < scan::SMALL
            && let Some((ascii, spelling)) = Encoded::short_escaping(input, position, encoder)
        {
            let stops = scan::stops_small(rest, ascii, spelling.high);
            if stops != 0 {
                return Ok(Scanned::Short { rest, stops, ascii, spelling });
            }
        }
        Err(run)
    }

    /// How the scanners escape the rest of the input, or `None` when a byte's fate there depends on the bytes around it:
    /// a `%` that the encoder keeps when two hex digits follow, or a non-ASCII character of a set that decides them one
    /// at a time.
    #[inline]
    fn escapes(&self) -> Option<Escapes> {
        let (ascii, spelling) = Encoded::short_escaping(self.input, self.position, &self.encoder)?;
        Some(Escapes::from_short(ascii, spelling))
    }

    /// The escaping of the rest of `input` from `position` under `encoder` as the escaping of short input takes it, the
    /// ASCII bytes of the class and the rest, or `None` as for [`escapes`](Encoded::escapes). Inlined where the encoder
    /// is a constant, so that its checks fold away and the escaping is constants in registers.
    #[expect(clippy::inline_always, reason = "a constant encoder's escaping must fold where it is called")]
    #[inline(always)]
    fn short_escaping(input: Input<'_>, position: usize, encoder: &Encoder) -> Option<(AsciiBits, Spelling)> {
        if Encoded::looks_around(encoder) && !Encoded::bytewise(input, position, encoder) {
            return None;
        }
        Some(Encoded::by_byte(input, encoder))
    }

    /// Whether the fate of a byte under `encoder` may depend on the bytes around it: that of a `%` that the encoder
    /// keeps when two hex digits follow, or of a non-ASCII character of a set that decides them one at a time.
    #[inline]
    fn looks_around(encoder: &Encoder) -> bool {
        encoder.percent() == Percent::KeepEscapes || encoder.set().decides_per_char()
    }

    /// The escaping of `input` under `encoder` where every byte is decided alone.
    #[expect(clippy::inline_always, reason = "as for `short_escaping`")]
    #[inline(always)]
    fn by_byte(input: Input<'_>, encoder: &Encoder) -> (AsciiBits, Spelling) {
        // The encoder's class already leaves out the space and `+` when a space becomes `+`, as `Escapes::new` does.
        let class = input.class(encoder);
        let spelling = Spelling {
            high: class.high(),
            case: encoder.hex_case(),
            plus: encoder.space() == Space::Plus,
        };
        (class.ascii(), spelling)
    }

    /// Whether the rest of `input` from `position` has no byte whose fate under `encoder` depends on the bytes around
    /// it: no `%` when the encoder keeps escapes, and no non-ASCII byte of text when its set decides characters one at
    /// a time. Out of line, since most encoders do neither.
    #[inline(never)]
    fn bytewise(input: Input<'_>, position: usize, encoder: &Encoder) -> bool {
        let rest = input.bytes().get(position..).unwrap_or_default();
        if encoder.percent() == Percent::KeepEscapes && scan::find_percent(rest).is_some() {
            return false;
        }
        !(matches!(input, Input::Text(_)) && encoder.set().decides_per_char() && !rest.is_ascii())
    }

    /// The length of the rest of the output under `escapes`: three bytes for each byte escaped, one for each byte copied
    /// and for a space written as `+`, which is counted with the bytes copied, in the same pass. Inlined with
    /// [`encoded_len`](Encoded::encoded_len), so that the count of short input takes a constant encoder's class in
    /// registers.
    #[expect(clippy::inline_always, reason = "see above")]
    #[inline(always)]
    fn counted_len(&self, escapes: &Escapes) -> usize {
        let rest = self.input.bytes().get(self.position..).unwrap_or_default();
        let class = if escapes.spelling().plus {
            escapes.class().with_byte(b' ')
        } else {
            *escapes.class()
        };
        rest.len().saturating_add(scan::count_stops(rest, &class).saturating_mul(2))
    }

    /// The length of the run at the start of `rest` that stays as it is, by the class `scan`.
    fn literal_run(&self, rest: &[u8], scan: &ScanClass) -> usize {
        let set = self.encoder.set();
        let mut run = 0;
        loop {
            run += scan::find_stop(rest.get(run..).unwrap_or_default(), scan);
            let Some(&byte) = rest.get(run) else {
                return run;
            };
            if byte == b'%' && self.encoder.percent() == Percent::KeepEscapes && hex::escape_at(rest, run).is_some() {
                run += 3;
                continue;
            }
            match self.input {
                Input::Text(_) if !byte.is_ascii() && set.decides_per_char() => match char_at(rest, run) {
                    Some(c) if set.contains_char(c) => run += c.len_utf8(),
                    Some(_) | None => return run,
                },
                Input::Text(_) | Input::Octets(_) => return run,
            }
        }
    }

    /// The number of bytes from `at` that are escaped one after another, from 0 when the byte at `at` stays.
    fn escaped_run(&self, bytes: &[u8], at: usize, scan: &ScanClass) -> usize {
        let set = self.encoder.set();
        let mut end = at;
        while let Some(&byte) = bytes.get(end) {
            if scan.passes(byte) || byte == b'%' && self.encoder.percent() == Percent::KeepEscapes && hex::escape_at(bytes, end).is_some() {
                break;
            }
            match self.input {
                Input::Text(_) if !byte.is_ascii() && set.decides_per_char() => match char_at(bytes, end) {
                    Some(c) if set.contains_char(c) => break,
                    Some(c) => end += c.len_utf8(),
                    None => end += 1,
                },
                Input::Text(_) | Input::Octets(_) => end += 1,
            }
        }
        end - at
    }

    /// Writes the rest of the output to `sink`: text that needs no escape in one piece, without a batch.
    ///
    /// Inlined where it is called, as [`into_cow`](Encoded::into_cow) is, up to the class scan and the escaping of short
    /// input, so that a constant encoder's class and spelling stay constants there. A hint alone is not enough: a crate
    /// that calls `encode_to_slice` in two places got it out of line, and 8 bytes took 2.6 times as long on the M3 Max.
    #[expect(clippy::inline_always, reason = "see above")]
    #[inline(always)]
    fn write_pieces<S: Sink>(&self, sink: &mut S) -> Result<(), S::Full> {
        if let Some(short) = Encoded::scan_short(self.input, self.position, &self.encoder) {
            return short.put(sink);
        }
        match Encoded::scan_rest(self.input, self.position, &self.encoder) {
            Ok(scanned) => scanned.put(sink),
            // A copy, made only here: an `Encoded` whose address goes to a call is stored whole before the first byte is
            // looked at.
            Err(run) => self.clone().write_escaped_from(sink, run),
        }
    }

    /// [`write_pieces`](Encoded::write_pieces) once the class scan has stopped `run` bytes in, before the end.
    #[inline(never)]
    fn write_escaped_from<S: Sink>(&self, sink: &mut S, run: usize) -> Result<(), S::Full> {
        self.write_rest(sink, self.escapes().as_ref(), run)
    }

    /// Writes the rest of the output to `sink`, `run` bytes of it known to stay as they are: by the scanners when
    /// `escapes` says how, a run or an escape at a time otherwise.
    ///
    /// A sink that is a slice with room for a step of the kernel takes the output in place, and the end of it, where
    /// the kernel stops for want of room, a step at a time through a small buffer, which the slice takes or refuses
    /// whole, so that a slice too short fails as it would piece by piece. Any other sink takes the output in batches.
    fn write_rest<S: Sink>(&self, sink: &mut S, escapes: Option<&Escapes>, run: usize) -> Result<(), S::Full> {
        let Some(escapes) = escapes else {
            return self.write_one_by_one(sink);
        };
        if S::DIRECT && sink.room().len() >= 64 {
            let at = self.escape_into(sink, escapes, self.position, run)?;
            return self.write_steps(sink, escapes, at);
        }
        let mut batched = Batched::new(sink, escapes.class().high() == HighBytes::Stop);
        let at = self.escape_into(&mut batched, escapes, self.position, run)?;
        // A batch makes room by writing what it gathered, and an empty batch has room for any step of the kernel.
        debug_assert_eq!(at, self.input.bytes().len(), "a batch stopped the escaping before the end of the input");
        batched.finish()
    }

    /// Writes the output from `at` to `sink` a step of the kernel at a time, each through a small buffer that the sink
    /// takes or refuses whole: the end of a slice, too short for the kernel to write into.
    fn write_steps<S: Sink>(&self, sink: &mut S, escapes: &Escapes, mut at: usize) -> Result<(), S::Full> {
        while let Some(rest) = self.input.bytes().get(at..).filter(|rest| !rest.is_empty()) {
            let mut small = [0u8; 64];
            let (read, written) = scan::encode(rest, escapes, &mut small);
            let cut = self.cut_char(at + read, escapes.class());
            // 64 bytes are room for any step of the kernel, so every step reads a whole character.
            debug_assert!(read > cut, "a step of the kernel into 64 bytes of room read no whole character at {at}");
            if read <= cut {
                break;
            }
            sink.put(small.get(..written - cut).unwrap_or_default())?;
            at += read - cut;
        }
        Ok(())
    }

    /// Writes the output from `at` by the scanners into the room of `sink`, `run` bytes of it known to stay as they are,
    /// and returns where it stopped: the end of the input, or where `sink` had no room left to make.
    ///
    /// A run of sixteen bytes or more, or one that ends the input, is copied, and anything else goes through the
    /// escaping kernel. The kernel goes on past short runs and stops at a long one, whose length the class scan then
    /// finds, so a caller that knows no run passes 0.
    fn escape_into<S: Sink>(&self, sink: &mut S, escapes: &Escapes, mut at: usize, mut run: usize) -> Result<usize, S::Full> {
        let bytes = self.input.bytes();
        let class = escapes.class();
        loop {
            if run >= 16 || run > 0 && at + run == bytes.len() {
                if let Some(piece) = self.input.piece(at, at + run) {
                    sink.text(piece)?;
                }
                at += run;
            }
            let Some(rest) = bytes.get(at..).filter(|rest| !rest.is_empty()) else {
                return Ok(at);
            };
            let (read, written) = scan::encode(rest, escapes, sink.room());
            // The kernel copies the bytes of a character that are past a stop, which go again with the rest of it.
            let cut = self.cut_char(at + read, class);
            if read <= cut {
                if !sink.make_room()? {
                    return Ok(at);
                }
                run = 0;
                continue;
            }
            sink.advance(written - cut);
            at += read - cut;
            run = match bytes.get(at..) {
                Some(rest) if !rest.is_empty() => scan::find_stop(rest, class),
                Some(_) | None => 0,
            };
        }
    }

    /// How many bytes before `end` begin a character that continues past it. Only a class that passes non-ASCII bytes
    /// copies such bytes as they are; any other escapes them one at a time.
    fn cut_char(&self, end: usize, class: &ScanClass) -> usize {
        match self.input {
            Input::Text(text) if class.high() == HighBytes::Pass => (0..4)
                .find(|&back| end.checked_sub(back).is_some_and(|start| text.is_char_boundary(start)))
                .unwrap_or(0),
            Input::Text(_) | Input::Octets(_) => 0,
        }
    }

    /// Writes the rest of the output a run or an escape at a time, through a batch, for the encoders the scanners
    /// cannot escape for.
    fn write_one_by_one<S: Sink>(&self, sink: &mut S) -> Result<(), S::Full> {
        let mut batched = Batched::new(sink, false);
        let bytes = self.input.bytes();
        let scan = self.input.class(&self.encoder);
        let mut at = self.position;
        while at < bytes.len() {
            let run = self.literal_run(bytes.get(at..).unwrap_or_default(), &scan);
            if let Some(piece) = self.input.piece(at, at + run) {
                batched.text(piece)?;
            }
            at += run;
            let escaped = self.escaped_run(bytes, at, &scan);
            for &byte in bytes.get(at..at + escaped).unwrap_or_default() {
                if let Some(escape) = self.escape(byte) {
                    batched.text(escape)?;
                }
            }
            at += escaped;
        }
        batched.finish()
    }

    /// Writes the rest of the output into `out` and returns its length, or `None` when it does not fit.
    #[expect(clippy::inline_always, reason = "inlined with `encode_to_slice`, as `write_pieces` is")]
    #[inline(always)]
    pub(crate) fn write_to_slice(&self, out: &mut [u8]) -> Option<usize> {
        let mut sink = SliceSink::new(out);
        self.write_pieces(&mut sink).ok()?;
        Some(sink.len())
    }

    /// Appends the rest of the output to `out`, as [`Encoder::encode_into`] appends the output of its text: the way to
    /// append the output of [`Encoder::encode_bytes`] or [`form::encode`](crate::form::encode) to a string without a
    /// `Formatter`.
    ///
    /// ```
    /// let mut body = String::from("q=");
    /// pct::form::encode("a b&c").encode_into(&mut body);
    /// pct::whatwg::COMPONENT
    ///     .encode_bytes(b"\xFF/")
    ///     .encode_into(&mut body);
    /// assert_eq!(body, "q=a+b%26c%FF%2F");
    /// ```
    #[cfg(feature = "alloc")]
    #[expect(clippy::inline_always, reason = "inlined with `Encoder::encode_into`, as `write_pieces` is")]
    #[inline(always)]
    pub fn encode_into(&self, out: &mut String) {
        let Ok(()) = self.write_pieces(out);
    }

    /// The escape of `byte`, which does not stay as it is: `+` for a space the encoder writes so, `%HH` otherwise.
    fn escape(&self, byte: u8) -> Option<&'static str> {
        match (byte, self.encoder.space()) {
            (b' ', Space::Plus) => Some("+"),
            (other, Space::FromSet | Space::Plus) => hex::escape_str(other, self.encoder.hex_case()),
        }
    }
}

impl<'a> Iterator for Encoded<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        let rest = self.input.bytes().get(self.position..)?;
        let &first = rest.first()?;
        let (piece, len) = match self.literal_run(rest, &self.input.class(&self.encoder)) {
            0 => (self.escape(first)?, 1),
            run => (self.input.piece(self.position, self.position + run)?, run),
        };
        self.position += len;
        Some(piece)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = self.input.bytes().len().saturating_sub(self.position);
        (usize::from(left > 0), Some(left))
    }
}

impl FusedIterator for Encoded<'_> {}

impl fmt::Display for Encoded<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write_pieces(f)
    }
}

/// Where the output of an encoder goes.
trait Sink {
    /// Why output was not taken.
    type Full;

    /// Whether the output may go into the sink in place, the kernel writing into its [`room`](Sink::room), rather than
    /// through a [`Batched`]: a caller's slice, whose room is the rest of it.
    const DIRECT: bool = false;

    /// The bytes after the output so far, which a direct sink lets the kernel fill; [`advance`](Sink::advance) then
    /// counts what was written there.
    fn room(&mut self) -> &mut [u8] {
        &mut []
    }

    /// Counts `len` bytes written into the room as output.
    fn advance(&mut self, len: usize) {
        let _ = len;
    }

    /// Makes room after a step of the kernel that wrote nothing for want of it, and says whether there is more; a sink
    /// whose room is all it has makes none.
    fn make_room(&mut self) -> Result<bool, Self::Full> {
        Ok(false)
    }

    /// Appends a run of the input that stays as it is.
    fn text(&mut self, text: &str) -> Result<(), Self::Full>;

    /// Appends gathered output, whole characters: escapes, the `+` of spaces and copied runs.
    fn put(&mut self, bytes: &[u8]) -> Result<(), Self::Full>;

    /// Appends gathered output that is ASCII alone.
    fn put_ascii(&mut self, bytes: &[u8]) -> Result<(), Self::Full> {
        self.put(bytes)
    }
}

#[cfg(feature = "alloc")]
impl Sink for String {
    type Full = Infallible;

    fn text(&mut self, text: &str) -> Result<(), Infallible> {
        self.push_str(text);
        Ok(())
    }

    fn put(&mut self, bytes: &[u8]) -> Result<(), Infallible> {
        // Writing to a `String` never fails.
        let _ = put_text(self, bytes);
        Ok(())
    }

    fn put_ascii(&mut self, bytes: &[u8]) -> Result<(), Infallible> {
        self.push_str(ascii_str(bytes));
        Ok(())
    }
}

impl Sink for SliceSink<'_> {
    type Full = NoRoom;

    const DIRECT: bool = true;

    fn room(&mut self) -> &mut [u8] {
        self.room()
    }

    fn advance(&mut self, len: usize) {
        self.advance(len);
    }

    #[inline]
    fn text(&mut self, text: &str) -> Result<(), NoRoom> {
        SliceSink::put(self, text.as_bytes())
    }

    // The slice takes bytes, so they are copied as they are; a debug build checks that they are whole characters, as
    // the sinks of text do.
    #[inline]
    fn put(&mut self, bytes: &[u8]) -> Result<(), NoRoom> {
        debug_assert!(str::from_utf8(bytes).is_ok(), "gathered output of whole characters holds {bytes:?}");
        SliceSink::put(self, bytes)
    }
}

impl Sink for fmt::Formatter<'_> {
    type Full = fmt::Error;

    fn text(&mut self, text: &str) -> fmt::Result {
        self.write_str(text)
    }

    fn put(&mut self, bytes: &[u8]) -> fmt::Result {
        put_text(self, bytes)
    }

    fn put_ascii(&mut self, bytes: &[u8]) -> fmt::Result {
        self.write_str(ascii_str(bytes))
    }
}

/// Writes `bytes`, gathered output of whole characters and so UTF-8, as text. The check is ASCII's fast path for nearly
/// all of it.
#[inline]
fn put_text<W: Write>(out: &mut W, bytes: &[u8]) -> fmt::Result {
    match str::from_utf8(bytes) {
        Ok(text) => out.write_str(text),
        Err(_) => put_lossy(out, bytes),
    }
}

/// Writes `bytes`, which a kernel left with a cut character, as text with U+FFFD for each invalid sequence: the same in
/// every sink of text. It cannot happen, and a debug build stops here.
#[cold]
fn put_lossy<W: Write>(out: &mut W, bytes: &[u8]) -> fmt::Result {
    debug_assert!(str::from_utf8(bytes).is_ok(), "gathered output of whole characters holds {bytes:?}");
    for chunk in bytes.utf8_chunks() {
        out.write_str(chunk.valid())?;
        if !chunk.invalid().is_empty() {
            out.write_char(char::REPLACEMENT_CHARACTER)?;
        }
    }
    Ok(())
}

/// `bytes`, which are ASCII alone, as text, without the UTF-8 check: on an encoded URL that check took 11 ns of the
/// 83 ns of encoding it on an Apple M3 Max (the measurement of 2026-12-20), since the batches it ran on are short.
fn ascii_str(bytes: &[u8]) -> &str {
    debug_assert!(bytes.is_ascii(), "a batch of ASCII alone holds {bytes:?}");
    #[expect(unsafe_code, reason = "text of ASCII bytes without the UTF-8 check that ASCII never fails")]
    // SAFETY: the callers pass output of a class that stops at every non-ASCII byte, from one of two places: a batch
    // made for such a class (`Batched::new`), into which only runs that the class passed, escapes and `+` are written,
    // and the whole output of short input (`put_escaped`), which the short kernels write from the same runs, escapes
    // and `+`. All are bytes below 0x80, and every sequence of bytes below 0x80 is UTF-8. The vector class tests never
    // pass a non-ASCII byte for such a class, and the backend tests and fuzz targets compare every byte of every
    // kernel's output, the short kernels' included, with the scalar encoder's.
    let text = unsafe { str::from_utf8_unchecked(bytes) };
    text
}

impl Sink for Counter {
    type Full = Infallible;

    fn text(&mut self, text: &str) -> Result<(), Infallible> {
        self.0 = self.0.saturating_add(text.len());
        Ok(())
    }

    fn put(&mut self, bytes: &[u8]) -> Result<(), Infallible> {
        self.0 = self.0.saturating_add(bytes.len());
        Ok(())
    }
}

/// A sink that gathers output in a [`Batch`] on its way to `sink`, so that a stretch of short runs and escapes costs one
/// write to `sink` per batch. The escaping kernel writes into the batch's room.
struct Batched<'s, S: Sink> {
    /// The output gathered so far.
    batch: Batch,
    /// Where the batch goes when it is full or done.
    sink: &'s mut S,
}

impl<'s, S: Sink> Batched<'s, S> {
    /// An empty batch on its way to `sink`, of ASCII alone when `ascii` says so: a class that stops at every non-ASCII
    /// byte passes ASCII alone, and escapes and the `+` of a space are ASCII, so the runs it copies and everything the
    /// escaping kernel writes is.
    const fn new(sink: &'s mut S, ascii: bool) -> Batched<'s, S> {
        Batched {
            batch: Batch::new(ascii),
            sink,
        }
    }

    /// Writes what is gathered to the sink. It takes the batch by reference, as every method does, so that the bytes on
    /// the stack are never moved.
    fn finish(&mut self) -> Result<(), S::Full> {
        self.batch.flush(self.sink)
    }
}

impl<S: Sink> Sink for Batched<'_, S> {
    type Full = S::Full;

    fn room(&mut self) -> &mut [u8] {
        self.batch.room()
    }

    fn advance(&mut self, len: usize) {
        self.batch.fill(len);
    }

    fn make_room(&mut self) -> Result<bool, S::Full> {
        if self.batch.is_empty() {
            return Ok(false);
        }
        self.batch.flush(self.sink)?;
        Ok(true)
    }

    fn text(&mut self, text: &str) -> Result<(), S::Full> {
        self.batch.piece(self.sink, text)
    }

    fn put(&mut self, bytes: &[u8]) -> Result<(), S::Full> {
        self.batch.flush(self.sink)?;
        self.sink.put(bytes)
    }
}

/// Output gathered on the stack, so that a stretch of short runs and escapes costs one write to the sink per batch,
/// and a `String` one reservation. The escaping kernel writes into its room.
struct Batch {
    /// Whole characters of output.
    bytes: [u8; 256],
    /// How many bytes are filled.
    len: usize,
    /// Whether every byte that can be gathered is ASCII, so that a sink of text takes the batch without a UTF-8 check.
    ascii: bool,
}

impl Batch {
    /// An empty batch, of ASCII alone when `ascii` says so.
    const fn new(ascii: bool) -> Batch {
        Batch {
            bytes: [0; 256],
            len: 0,
            ascii,
        }
    }

    /// Whether nothing is gathered.
    const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The bytes not yet filled.
    fn room(&mut self) -> &mut [u8] {
        self.bytes.get_mut(self.len..).unwrap_or_default()
    }

    /// Counts the first `len` bytes of the room as filled.
    fn fill(&mut self, len: usize) {
        self.len = (self.len + len).min(self.bytes.len());
    }

    /// Adds `piece`: to the batch, after writing what was gathered when it does not fit beside it, or straight to the
    /// sink when it is longer than half a batch.
    fn piece<S: Sink>(&mut self, sink: &mut S, piece: &str) -> Result<(), S::Full> {
        if piece.len() > self.bytes.len() / 2 {
            self.flush(sink)?;
            return sink.text(piece);
        }
        if piece.len() > self.bytes.len() - self.len {
            self.flush(sink)?;
        }
        self.len = copy_into(&mut self.bytes, self.len, piece.as_bytes());
        Ok(())
    }

    /// Writes what was gathered and empties the batch.
    fn flush<S: Sink>(&mut self, sink: &mut S) -> Result<(), S::Full> {
        let len = mem::replace(&mut self.len, 0);
        match self.bytes.get(..len) {
            Some(gathered) if !gathered.is_empty() && self.ascii => sink.put_ascii(gathered),
            Some(gathered) if !gathered.is_empty() => sink.put(gathered),
            Some(_) | None => Ok(()),
        }
    }
}

#[cfg(test)]
#[cfg(feature = "alloc")]
mod tests {
    use crate::{HexCase, NonAscii, Percent, Space, rfc3986, whatwg};
    use std::{borrow::Cow, format};

    #[test]
    fn kept_escapes_are_borrowed_with_the_text_around_them() {
        let encoder = rfc3986::QUERY.encoder().with_percent(Percent::KeepEscapes);
        assert!(matches!(encoder.encode("a%41b").into_cow(), Cow::Borrowed("a%41b")));
        assert_eq!(encoder.encode("a%4 %41").into_cow(), "a%254%20%41");
        assert_eq!(encoder.encode_bytes(b"%41\xFF").to_string(), "%41%FF");
    }

    #[test]
    fn display_matches_the_pieces_across_batch_boundaries() {
        let encoder = rfc3986::UNRESERVED.encoder();
        let s = format!("{}{}{}", "a".repeat(100), " ".repeat(40), "b".repeat(70));
        let pieces: String = encoder.encode(&s).collect();
        assert_eq!(format!("{}", encoder.encode(&s)), pieces);
        assert_eq!(encoder.encode(&s).to_string(), pieces);
        assert_eq!(pieces.len(), 100 + 120 + 70);
    }

    #[test]
    fn to_string_matches_display_at_every_length_and_position() {
        let encoders = [rfc3986::UNRESERVED.encoder(), rfc3986::QUERY.encoder().with_percent(Percent::KeepEscapes)];
        let base = "ab cd%41é~/?x".repeat(12);
        for encoder in encoders {
            for len in 0..=base.len() {
                let Some(text) = base.get(..len) else {
                    continue;
                };
                for skip in [0, 1, 3] {
                    let mut encoded = encoder.encode(text);
                    let mut octets = encoder.encode_bytes(text.as_bytes());
                    encoded.by_ref().take(skip).for_each(drop);
                    octets.by_ref().take(skip).for_each(drop);
                    assert_eq!(encoded.to_string(), format!("{encoded}"), "{text:?} after {skip} pieces");
                    assert_eq!(octets.to_string(), format!("{octets}"), "{text:?} after {skip} pieces");
                }
            }
        }
    }

    #[test]
    fn to_string_matches_display_with_one_or_two_bytes_to_escape() {
        // The short and medium lengths, at which one or two bytes to escape are written around the runs, in every
        // spelling: hex digits in either case, a space as `+`, non-ASCII bytes escaped or kept, text and octets. Miri
        // runs the portable backend, which writes no runs around escapes.
        if cfg!(miri) {
            return;
        }
        let encoders = [
            rfc3986::UNRESERVED.encoder(),
            whatwg::COMPONENT.with_hex_case(HexCase::Lower),
            whatwg::COMPONENT.with_space(Space::Plus),
            rfc3986::UNRESERVED.with_non_ascii(NonAscii::Keep).encoder(),
        ];
        let inserts = [" ", "+", "%", "/", "é", "€", " é", "%2"];
        for encoder in encoders {
            for len in 0..70 {
                for first in 0..len {
                    for (k, insert) in inserts.iter().enumerate() {
                        let second = (first + 3 + k * 7) % len.max(1);
                        let mut text: Vec<char> = (0..len).map(|i| char::from(b"abcXYZ019-._~"[i % 13])).collect();
                        let other = inserts.get((k + 3) % inserts.len()).copied().unwrap_or_default();
                        for (at, piece) in [(first, *insert), (second, other)].into_iter().take(1 + k % 2) {
                            if let Some(slot) = text.get_mut(at) {
                                *slot = piece.chars().next().unwrap_or('a');
                            }
                        }
                        let text: String = text.into_iter().collect();
                        let encoded = encoder.encode(&text);
                        let octets = encoder.encode_bytes(text.as_bytes());
                        assert_eq!(encoded.to_string(), format!("{encoded}"), "{text:?}");
                        assert_eq!(octets.to_string(), format!("{octets}"), "{text:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn into_cow_borrows_only_unchanged_input() {
        let encoder = rfc3986::SEGMENT.encoder();
        assert!(matches!(encoder.encode("").into_cow(), Cow::Borrowed("")));
        assert!(matches!(encoder.encode_bytes(b"abc").into_cow(), Cow::Borrowed("abc")));
        assert!(matches!(encoder.encode("é").into_cow(), Cow::Owned(s) if s == "%C3%A9"));
    }

    #[test]
    fn size_hint_bounds_the_piece_count() {
        let mut pieces = rfc3986::SEGMENT.encoder().encode("a b");
        assert_eq!(pieces.size_hint(), (1, Some(3)));
        assert_eq!(pieces.by_ref().count(), 3);
        assert_eq!(pieces.size_hint(), (0, Some(0)));
    }
}
