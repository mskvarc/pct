//! Every scanner backend this CPU runs, by name, for the tests and the fuzz targets that compare them with the scalar
//! scanners.
//!
//! Each list starts with the dispatch and the portable forms, which every build has, and goes on with the
//! [`Variants`] of the build's backend, which lists its own entry points.

#[cfg(feature = "alloc")]
pub(crate) use crate::scan::DecodeWhole as ModeUnderTest;
#[cfg(not(feature = "alloc"))]
pub(crate) use crate::scan::mode::Mode as ModeUnderTest;
#[cfg(feature = "alloc")]
use crate::scan::whole::Decoded;
use crate::{
    hex,
    scan::{
        self,
        AsciiBits,
        Escapes,
        Filled,
        HighBytes,
        NoRoom,
        Room,
        SHORT,
        ScanClass,
        Spelling,
        backend,
        finish::Slice,
        mode::{Mode, Valid},
        room::SLACK,
        room_for,
        scalar,
    },
};
use alloc::vec::Vec;

/// A class scan under test.
pub(crate) type FindStop = fn(&[u8], &ScanClass) -> usize;
/// An escape check under test.
pub(crate) type Validate = fn(&[u8]) -> Result<(), usize>;
/// A decoder under test in the mode of its list: the position of the first `%` that starts no escape in a strict mode,
/// `None` otherwise.
pub(crate) type Decode = fn(&[u8], &mut Vec<u8>) -> Option<usize>;
/// A count of the bytes a class stops at, under test.
pub(crate) type CountStops = fn(&[u8], &ScanClass) -> usize;
/// An escaping kernel under test.
pub(crate) type Encode = fn(&[u8], &Escapes, &mut Room<'_>) -> (usize, usize);

/// A short escaping under test, given the room of input shorter than [`SMALL`](scan::SMALL) bytes: `None` when every
/// byte stays as it is.
pub(crate) type EncodeShort = fn(&[u8], &Escapes, &mut [u8; room_for(4)]) -> Option<usize>;

/// The scan before a short escaping, given the ASCII bytes of the class and its treatment of non-ASCII bytes.
pub(crate) type StopsSmall = fn(&[u8], AsciiBits, HighBytes) -> u64;
/// The escaping after that scan, given what it found and the class again, into the room at the start of a slice that
/// the number of sixteens of the input takes.
pub(crate) type EscapeSmall = fn(&[u8], u64, AsciiBits, Spelling, &mut [u8]) -> Option<usize>;
/// The same into a new vector.
#[cfg(feature = "alloc")]
pub(crate) type EscapeToVec = fn(&[u8], u64, AsciiBits, Spelling) -> Vec<u8>;

/// Whether every byte that a class does not pass belongs to an escape, as [`scan::members`] says.
pub(crate) type Members = fn(&[u8], &ScanClass) -> bool;

/// The entry points a backend adds to the comparisons, each by name. The portable backend adds its short scans alone,
/// since the dispatch is its entry point for the rest.
#[derive(Default)]
pub(crate) struct Variants {
    /// Class scans.
    pub(crate) find_stops: Vec<(&'static str, FindStop)>,
    /// Class scans of fewer than 32 bytes.
    pub(crate) find_stop_shorts: Vec<(&'static str, FindStop)>,
    /// Counts of stops among fewer than 32 bytes.
    pub(crate) count_stop_shorts: Vec<(&'static str, CountStops)>,
    /// Counts of stops.
    pub(crate) count_stops: Vec<(&'static str, CountStops)>,
    /// Escaping kernels, which leave input of fewer than 32 bytes to their caller.
    pub(crate) encodes: Vec<(&'static str, Encode)>,
    /// Escapings of input shorter than 64 bytes in one step.
    pub(crate) encode_shorts: Vec<(&'static str, EncodeShort)>,
    /// Escape checks.
    pub(crate) validates: Vec<(&'static str, Validate)>,
    /// Checks of members and escapes in one pass.
    pub(crate) members: Vec<(&'static str, Members)>,
}

/// Escapes `src` into `out` as an encoder does for a sink: the bytes that `stops` finds, by `escape`.
pub(crate) fn spelled_small(src: &[u8], escapes: &Escapes, out: &mut [u8; room_for(4)], stops: StopsSmall, escape: EscapeSmall) -> Option<usize> {
    let (ascii, spelling) = escapes.short();
    let stops = stops(src, ascii, spelling.high);
    if stops == 0 { None } else { escape(src, stops, ascii, spelling, out) }
}

/// Escapes `src` into `out` by the escaping that the dispatch picks.
fn dispatched(src: &[u8], escapes: &Escapes, out: &mut [u8; room_for(4)]) -> Option<usize> {
    spelled_small(src, escapes, out, scan::stops_small, |src, stops, ascii, spelling, out| {
        by_sixteens!(src.len(), |N| Some(scan::escape_small::<N, { room_for(N) }>(
            src,
            stops,
            ascii,
            spelling,
            Room::of(out).slot()?
        )))
    })
}

/// Escapes `src` into `out` by the scalar loop.
fn scalar_spelled(src: &[u8], escapes: &Escapes, out: &mut [u8; room_for(4)]) -> Option<usize> {
    let stops: StopsSmall = |src, ascii, high| u64::from(scalar::find_stop(src, &ScanClass::from_ascii(ascii, high)) != src.len());
    spelled_small(src, escapes, out, stops, |src, _, ascii, spelling, out| {
        Some(scalar::escape_small::<{ room_for(4) }>(src, ascii, spelling, Room::of(out).slot()?))
    })
}

/// Escapes `src` into `out` by way of the new vector that `vector` makes from what `stops` finds.
#[cfg(feature = "alloc")]
pub(crate) fn spelled_vector(src: &[u8], escapes: &Escapes, out: &mut [u8; room_for(4)], stops: StopsSmall, vector: EscapeToVec) -> Option<usize> {
    let (ascii, spelling) = escapes.short();
    let stops = stops(src, ascii, spelling.high);
    if stops == 0 {
        return None;
    }
    let octets = vector(src, stops, ascii, spelling);
    out.get_mut(..octets.len())?.copy_from_slice(&octets);
    Some(octets.len())
}

/// Checks the escapes of `bytes` by `short` up to [`TWO_VECTORS`](scan::TWO_VECTORS) bytes, by `medium` below
/// [`SMALL`](scan::SMALL), and by the scalar check from there.
pub(crate) fn short_check(short: Validate, medium: Validate, bytes: &[u8]) -> Result<(), usize> {
    if bytes.len() <= scan::TWO_VECTORS {
        short(bytes)
    } else if bytes.len() < scan::SMALL {
        medium(bytes)
    } else {
        scalar::validate(bytes)
    }
}

/// What a decoder of a whole input gave, appended to `out`: the fault, if it reported one.
#[cfg(feature = "alloc")]
pub(crate) fn whole<'a>(decoded: impl Decoded<'a>, out: &mut Vec<u8>) -> Option<usize> {
    match decoded.into_result() {
        Ok(octets) => {
            out.extend_from_slice(&octets);
            None
        }
        Err(error) => Some(error.index()),
    }
}

/// Decodes `src` in mode `M` by `into`, first into a slice longer than the input, whose bytes past the output it must
/// leave as they are, then into one of the exact length of the output, which must give the same, and into one a byte
/// shorter, which it must refuse. Appends the output to `out` and gives the fault, if there is one.
pub(crate) fn into_slices<M: Mode>(src: &[u8], into: impl Fn(&mut [u8]) -> Filled, out: &mut Vec<u8>) -> Option<usize> {
    const UNTOUCHED: u8 = 0xA5;
    let mut roomy = alloc::vec![UNTOUCHED; src.len() + 80];
    let len = match into(&mut roomy) {
        Ok(Ok(len)) => len,
        Ok(Err(at)) => return Some(at),
        Err(NoRoom) => 0,
    };
    let (output, rest) = roomy.split_at_checked(len).unwrap_or_default();
    // Input that breaks the precondition of the mode that checks nothing gives some output and no panic, and that is
    // all.
    if M::CHECKS || scalar::validate(src).is_ok() {
        assert!(rest.iter().all(|&byte| byte == UNTOUCHED), "a byte past the output of {len} was written");
        let mut exact = alloc::vec![0; len];
        assert!(
            matches!(into(&mut exact), Ok(Ok(filled)) if filled == len),
            "a slice of the exact length {len} was refused"
        );
        assert_eq!(exact, output, "a slice of the exact length got another output");
        if let Some(short) = len.checked_sub(1) {
            assert!(into(&mut alloc::vec![0; short]).is_err(), "a slice of {short} bytes took an output of {len}");
        }
    }
    out.extend_from_slice(output);
    None
}

/// The output of the scalar decoder for `src`, whose escapes are all valid: the reference of the decoders of valid
/// input.
pub(crate) fn scalar_decoded(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    assert_eq!(
        into_slices::<Valid>(src, |slice| scalar::decode::<Valid>(src, &mut Room::of(slice)), &mut out),
        None,
        "valid input has no fault"
    );
    out
}

/// Splits `form` into its sequences by the splitter of the build's backend, and checks each against the reference, which
/// reads a byte at a time: the same end and the same name, nothing known that the reference does not know, and all
/// that the reference knows of a name of at most 64 bytes and of the value of a sequence of at most 64 bytes, which
/// every splitter sees whole.
#[cfg(feature = "alloc")]
pub(crate) fn check_split(form: &[u8]) {
    let mut splitter = scan::Splitter::new();
    let mut rest = form;
    while !rest.is_empty() {
        let expected = scan::split::sequence(rest);
        let found = scan::take_sequence(&mut splitter, rest);
        let at = form.len() - rest.len();
        assert_eq!((found.end, found.name), (expected.end, expected.name), "at {at} of {:?}", form.escape_ascii());
        for (part, found, expected, whole) in [
            ("name", found.name_is, expected.name_is, expected.name <= 64),
            ("value", found.value_is, expected.value_is, expected.end <= 64),
        ] {
            assert!(found <= expected, "the {part} at {at} of {:?}", form.escape_ascii());
            assert!(found == expected || !whole, "the {part} at {at} of {:?}", form.escape_ascii());
        }
        rest = rest.get(found.end + 1..).unwrap_or_default();
    }
}

/// `common` followed by the entries of the build's backend.
fn with_backend<F>(common: impl IntoIterator<Item = (&'static str, F)>, backend: Vec<(&'static str, F)>) -> Vec<(&'static str, F)> {
    common.into_iter().chain(backend).collect()
}

/// The class scans this CPU runs.
pub(crate) fn find_stops() -> Vec<(&'static str, FindStop)> {
    let common: [(&str, FindStop); 2] = [("dispatch", scan::find_stop), ("words", scalar::find_stop_words)];
    with_backend(common, backend::variants().find_stops)
}

/// The class scans of fewer than 32 bytes this CPU runs.
pub(crate) fn find_stop_shorts() -> Vec<(&'static str, FindStop)> {
    let common: [(&str, FindStop); 1] = [("scalar", scalar::find_stop)];
    with_backend(common, backend::variants().find_stop_shorts)
}

/// The counts of stops among fewer than 32 bytes this CPU runs.
pub(crate) fn count_stop_shorts() -> Vec<(&'static str, CountStops)> {
    let common: [(&str, CountStops); 1] = [("scalar", scalar::count_stops)];
    with_backend(common, backend::variants().count_stop_shorts)
}

/// The counts of stops this CPU runs.
pub(crate) fn count_stops() -> Vec<(&'static str, CountStops)> {
    let common: [(&str, CountStops); 1] = [("dispatch", scan::count_stops)];
    with_backend(common, backend::variants().count_stops)
}

/// The escaping kernels this CPU runs. A vector kernel leaves input of fewer than 32 bytes to its caller.
pub(crate) fn encodes() -> Vec<(&'static str, Encode)> {
    let common: [(&str, Encode); 2] = [("dispatch", scan::encode), ("scalar", scalar::encode)];
    with_backend(common, backend::variants().encodes)
}

/// The escapings of input shorter than [`SMALL`](scan::SMALL) bytes in one step this CPU runs.
pub(crate) fn encode_shorts() -> Vec<(&'static str, EncodeShort)> {
    let common: [(&str, EncodeShort); 2] = [("small", dispatched), ("scalar", scalar_spelled)];
    #[cfg(feature = "alloc")]
    let common = common.into_iter().chain([(
        "vector",
        (|src, escapes, out| spelled_vector(src, escapes, out, scan::stops_small, scan::escape_to_vec)) as EncodeShort,
    )]);
    with_backend(common, backend::variants().encode_shorts)
}

/// Whether the output of `src` by `escapes` fits `room` with the slack that lets a kernel write without asking.
pub(crate) fn fits(src: &[u8], escapes: &Escapes, room: &Room<'_>) -> bool {
    room.len() >= scalar_len(src, escapes) + SLACK
}

/// The length of the output of `src` by `escapes`, a byte at a time.
fn scalar_len(src: &[u8], escapes: &Escapes) -> usize {
    src.iter().map(|&byte| usize::from(escapes.word(byte).to_le_bytes()[3])).sum()
}

/// The whole output of `encode` for `src`, called again and again as an encoder calls it, with `room` bytes of room per
/// call, whose bytes past the output of a call it must not count: the bytes a kernel leaves go to the scalar loop.
pub(crate) fn encode_all(encode: Encode, src: &[u8], escapes: &Escapes, room: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buffer = alloc::vec![0; room];
    let mut at = 0;
    while let Some(rest) = src.get(at..).filter(|rest| !rest.is_empty()) {
        let (mut read, mut written) = if rest.len() < SHORT {
            (0, 0)
        } else {
            encode(rest, escapes, &mut Room::of(&mut buffer))
        };
        if read == 0 {
            (read, written) = scalar::encode(rest, escapes, &mut Room::of(&mut buffer));
        }
        out.extend_from_slice(buffer.get(..written).unwrap_or_default());
        at += read;
    }
    out
}

/// The escape checks this CPU runs. The checks of short input take longer input to the scalar check.
pub(crate) fn validates() -> Vec<(&'static str, Validate)> {
    let common: [(&str, Validate); 3] = [
        ("dispatch", |bytes| scan::validate(bytes).map_err(|error| error.index())),
        ("out_of_line", scan::find_fault),
        ("scalar_short", |bytes| short_check(scalar::validate_short, scalar::validate_short, bytes)),
    ];
    with_backend(common, backend::variants().validates)
}

/// The checks of members and escapes this CPU runs.
pub(crate) fn members() -> Vec<(&'static str, Members)> {
    let common: [(&str, Members); 1] = [("dispatch", scan::members)];
    with_backend(common, backend::variants().members)
}

/// Whether every byte of `bytes` that `class` does not pass is the `%` of an escape or a digit of one, byte by byte.
pub(crate) const fn scalar_members(bytes: &[u8], class: &ScanClass) -> bool {
    let mut rest = bytes;
    while let [first, after @ ..] = rest {
        rest = match (first, after) {
            (b'%', [high, low, after @ ..]) if hex::decode_pair(*high, *low).is_some() => after,
            (byte, after) if *byte != b'%' && class.passes(*byte) => after,
            _ => return false,
        };
    }
    true
}

/// The decoders this CPU runs in mode `M`: into a caller's slice, and into a whole answer, which needs an allocator.
pub(crate) fn decodes<M: ModeUnderTest>() -> Vec<(&'static str, Decode)> {
    let mut common: Vec<(&str, Decode)> = Vec::new();
    common.push(("into", |src, out| {
        into_slices::<M>(src, |slice| scan::decode_into::<M, true>(src, Room::of(slice)), out)
    }));
    common.push(("scalar", |src, out| {
        into_slices::<M>(src, |slice| scalar::decode::<M>(src, &mut Room::of(slice)), out)
    }));
    common.push(("scalar_small", |src, out| {
        into_slices::<M>(
            src,
            |slice| {
                if src.len() < scan::SMALL {
                    scalar::decode_small::<M, _>(Slice::<true>::new(src, Room::of(slice)))
                } else {
                    scalar::decode::<M>(src, &mut Room::of(slice))
                }
            },
            out,
        )
    }));
    #[cfg(feature = "alloc")]
    common.push(("whole", |src, out| whole(scan::decode::<M>(src), out)));
    with_backend(common, backend::decodes::<M>())
}
