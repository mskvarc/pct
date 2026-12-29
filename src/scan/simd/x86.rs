//! The x86 backend: picks SSE2, SSSE3 or AVX2 for each call.
//!
//! SSE2 has no byte shuffle, on which the kernels of the other levels rest, so that level has kernels of its own in
//! `baseline`. Checking escapes and looking for a `%` take compares alone, and run there with the kernels of all levels.
//!
//! A target that enables AVX2 and POPCNT uses them directly. Otherwise, with `std`, the best level is detected once and
//! kept in one `AtomicU8` that every operation reads, which costs one relaxed load per call. Without `std` only the
//! features the target enables are used. At the AVX2 level the scan and the count of stops below 32 bytes, and the
//! decoding of up to 16 and of 33 to 48 bytes, run the SSSE3 code compiled in AVX2 functions, since AVX2 implies SSSE3,
//! which gives it the VEX form. Everything else uses 32-byte vectors: the scan and the count of longer input, all
//! escaping, the other decoding, and the validation of more than 32 bytes.
//!
//! The AVX2 level also takes POPCNT, which every AVX2 CPU has and which `avx2` does not enable: without it `count_ones`
//! compiles to about twenty instructions, and the stop count of [`count_stops`] runs one per chunk. At the SSSE3 level
//! only the stop count takes POPCNT, where the CPU has it, since Core 2 has SSSE3 without POPCNT and no other kernel of
//! that level gains from it (the x86 measurement of 2026-12-20).
//!
//! Every `feature_call!` here calls a function of a level the CPU has: an arm of `match level()` calls those of the
//! level that [`level`] returned, which was detected or which the target enables, and what [`WithAvx2::known`] gives
//! says the same of AVX2. These two make the values of [`WithSsse3`] and [`WithAvx2`], whose methods call the functions
//! of their level, and so do the entries of the module `variants`, each listed with the detection flag of its level,
//! which `detected` checks before it keeps the entry. An SSE2 function has its feature on every target, since the
//! `cfg_if!` of `scan` builds this backend only for targets that enable SSE2.
#![expect(
    clippy::inline_always,
    reason = "the dispatch of a short operation is a load and a compare before the call, and has callers enough to stay out of line"
)]

/// Expands to its items in a build that detects the level at run time: with `std`, on a target that does not enable
/// AVX2 and POPCNT, which would make AVX2 the level of every CPU the build runs on. The one place that names that build.
macro_rules! with_detection {
    ($($item:item)*) => {$(
        #[cfg(all(feature = "std", not(all(target_feature = "avx2", target_feature = "popcnt"))))]
        $item
    )*};
}

/// Expands what it is given only in a build of the AVX-512 experiment, `--cfg pct_avx512` on x86-64 with `std` to
/// detect the features: the one place that names that build, beside the declaration of the module `avx512` below.
///
/// `with_avx512! { items }` keeps the items, `with_avx512! { let … }` the statement, and `with_avx512!(return call)`
/// returns `feature_call!(call)` from the enclosing function on a CPU that runs the AVX-512 kernels, which the function
/// `avx512` of that module, in scope there, says.
macro_rules! with_avx512 {
    (return $($call:tt)*) => {
        with_avx512!(@built if avx512() {
            return feature_call!($($call)*);
        })
    };
    (let $($statement:tt)*) => {
        with_avx512!(@built let $($statement)*)
    };
    (@built $($tokens:tt)*) => {
        #[cfg(all(target_arch = "x86_64", pct_avx512, feature = "std"))]
        $($tokens)*
    };
    ($($item:item)*) => {$(
        with_avx512!(@built $item);
    )*};
}

/// Defines two functions with one body, each compiled with the features it names and documented apart: a sixteen-lane
/// kernel with SSSE3 and the same kernel in the VEX form inside the AVX2 level, or the stop count with and without
/// POPCNT.
macro_rules! one_body {
    (
        $(#[$first_doc:meta])*
        $first:ident: $first_features:literal,
        $(#[$second_doc:meta])*
        $second:ident: $second_features:literal,
        fn $(<$($generic:ident: $bound:path),+>)? ($($param:tt)*) -> $output:ty $body:block
    ) => {
        $(#[$first_doc])*
        #[target_feature(enable = $first_features)]
        fn $first $(<$($generic: $bound),+>)? ($($param)*) -> $output $body

        $(#[$second_doc])*
        #[target_feature(enable = $second_features)]
        fn $second $(<$($generic: $bound),+>)? ($($param)*) -> $output $body
    };
}

#[cfg(all(target_arch = "x86_64", pct_avx512, feature = "std"))]
mod avx512;
mod baseline;
#[cfg(any(test, pct_fuzzing))]
mod variants;
mod vector;

#[cfg(feature = "alloc")]
pub(crate) use crate::scan::simd::split::{Splitter, take_sequence};
#[cfg(any(test, pct_fuzzing))]
pub(crate) use crate::scan::simd::x86::variants::{decodes, variants};
use crate::scan::{
    AsciiBits,
    Escapes,
    HighBytes,
    Room,
    ScanClass,
    Slot,
    Spelling,
    mode::Mode,
    room::initialised,
    scalar,
    simd::{
        decoder::{self, Stored},
        encoder,
        stops,
        validator,
        vector::{Lookup as _, Vector as _, Words as _},
        wide::Pair,
        x86::vector::{Avx2, Baseline, Shuffle, Sse},
    },
    sink,
};
#[cfg(feature = "alloc")]
use crate::scan::{DecodeWhole, simd::split, whole::Whole};
#[cfg(feature = "alloc")]
use alloc::vec::Vec;
use core::{mem::MaybeUninit, slice};
with_detection! {
    use core::sync::atomic::{AtomicU8, Ordering};
}
with_avx512! {
    use crate::scan::simd::x86::avx512::{
        avx512,
        count_stops_avx512,
        decode_avx512,
        decode_small_avx512,
        encode_avx512,
        escape_small_avx512,
        find_stop_avx512,
        stops_small_avx512,
        validate_avx512,
    };
}

/// The x86 instruction sets the kernels use. Only [`level`] makes a value, so every value names a level this CPU runs.
#[cfg_attr(
    all(target_feature = "avx2", target_feature = "popcnt"),
    expect(dead_code, reason = "a target that enables AVX2 and POPCNT always runs the AVX2 level")
)]
#[cfg_attr(
    all(not(feature = "std"), not(all(target_feature = "avx2", target_feature = "popcnt"))),
    expect(dead_code, reason = "without std there is no detection, so AVX2 runs only where the target enables it")
)]
enum Level {
    /// SSE2 only.
    Sse2,
    /// SSE2 and SSSE3.
    Ssse3,
    /// SSE2, SSSE3, AVX2 and POPCNT.
    Avx2,
}

/// The best level this CPU runs.
#[cfg(all(target_feature = "avx2", target_feature = "popcnt"))]
const fn level() -> Level {
    Level::Avx2
}

/// Whether AVX2 is the level of every CPU this build runs on.
#[cfg(any(not(feature = "std"), all(target_feature = "avx2", target_feature = "popcnt")))]
const fn known_avx2() -> bool {
    matches!(level(), Level::Avx2)
}

/// The best level the target enables.
#[cfg(all(not(feature = "std"), not(all(target_feature = "avx2", target_feature = "popcnt"))))]
const fn level() -> Level {
    if cfg!(target_feature = "ssse3") { Level::Ssse3 } else { Level::Sse2 }
}

with_detection! {
    /// The detected level as its number, `0` until the first detection.
    static LEVEL: AtomicU8 = AtomicU8::new(0);

    /// The number of [`Level::Avx2`].
    const AVX2: u8 = 3;

    /// Whether AVX2 was detected.
    #[inline(always)]
    fn known_avx2() -> bool {
        LEVEL.load(Ordering::Relaxed) == AVX2
    }

    /// The best level this CPU runs.
    #[inline]
    fn level() -> Level {
        match LEVEL.load(Ordering::Relaxed) {
            1 => Level::Sse2,
            2 => Level::Ssse3,
            AVX2 => Level::Avx2,
            0 | 4..=u8::MAX => detect(),
        }
    }

    /// Detects the level and keeps it for later calls.
    #[cold]
    fn detect() -> Level {
        let (level, number) = if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("popcnt") {
            (Level::Avx2, AVX2)
        } else if std::is_x86_feature_detected!("ssse3") {
            (Level::Ssse3, 2)
        } else {
            (Level::Sse2, 1)
        };
        LEVEL.store(number, Ordering::Relaxed);
        level
    }
}

/// Whether the CPU has POPCNT, which the target enables.
#[cfg(target_feature = "popcnt")]
const fn popcnt() -> bool {
    true
}

/// Whether the CPU has POPCNT, from the detection that `std` keeps, one relaxed load per call.
#[cfg(all(feature = "std", not(target_feature = "popcnt")))]
#[inline]
fn popcnt() -> bool {
    std::is_x86_feature_detected!("popcnt")
}

/// Whether the CPU has POPCNT, which without `std` only the target can say.
#[cfg(all(not(feature = "std"), not(target_feature = "popcnt")))]
const fn popcnt() -> bool {
    false
}

/// The escape check, with SSE2.
#[target_feature(enable = "sse2")]
fn validate_sse2(bytes: &[u8]) -> Result<(), usize> {
    validator::validate(Sse::<Baseline>::new(), bytes)
}

/// The class scan, with SSE2.
#[target_feature(enable = "sse2")]
fn find_stop_sse2(hay: &[u8], class: &ScanClass) -> usize {
    baseline::class::find_stop(Sse::<Baseline>::new(), hay, class)
}

/// The count of the bytes a class stops at, with SSE2.
#[target_feature(enable = "sse2")]
fn count_stops_sse2(hay: &[u8], class: &ScanClass) -> usize {
    baseline::class::count_stops(Sse::<Baseline>::new(), hay, class)
}

/// The mask of the bytes a class stops at among fewer than 64, with SSE2.
#[target_feature(enable = "sse2")]
fn stops_small_sse2(hay: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    baseline::class::stops_small(Sse::<Baseline>::new(), hay, ascii, high)
}

/// The escaping kernel, with SSE2.
///
/// # Safety
///
/// As for [`encode`].
#[target_feature(enable = "sse2")]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
unsafe fn encode_sse2(src: &[u8], escapes: &Escapes, room: &mut Room<'_>, fits: bool) -> (usize, usize) {
    // SAFETY: the caller's promise is the same.
    unsafe { baseline::encode::encode(Sse::<Baseline>::new(), src, escapes, room, fits) }
}

/// The escaping of input of at most `COPY` bytes and fewer than 64 into an array, with SSE2.
#[target_feature(enable = "sse2")]
fn escape_small_sse2<const COPY: usize, const ROOM: usize>(src: &[u8], stops: u64, spelling: Spelling, out: Slot<'_, ROOM>) -> usize {
    baseline::encode::escape_small::<COPY, ROOM>(Sse::<Baseline>::new(), src, stops, spelling, out)
}

/// The escaping of input shorter than 64 bytes into a new vector, with SSE2.
#[cfg(feature = "alloc")]
#[target_feature(enable = "sse2")]
fn escape_to_vec_sse2(src: &[u8], stops: u64, spelling: Spelling) -> Vec<u8> {
    baseline::encode::escape_to_vec(Sse::<Baseline>::new(), src, stops, spelling)
}

/// The decoding of input of at most `COPY` bytes and fewer than 64, with SSE2. `TWICE` is twice `COPY`.
///
/// Out of line, as the functions of the other levels are because of their features. The target enables this one, so
/// that the kernel would otherwise become a part of every caller, where its registers and its stack cost short text
/// that nothing changes.
#[target_feature(enable = "sse2")]
#[inline(never)]
fn decode_small_sse2<M: Mode, F: Stored, const COPY: usize, const TWICE: usize>(finish: F) -> F::Answer {
    baseline::decode::decode_small::<M, F, COPY, TWICE>(Sse::<Baseline>::new(), finish)
}

/// The decoding of input of 64 bytes or more, with SSE2, out of line as [`decode_small_sse2`] is.
#[target_feature(enable = "sse2")]
#[inline(never)]
fn decode_long_sse2<M: Mode, F: Stored>(finish: F, first: usize) -> F::Answer {
    #[expect(unsafe_code, reason = "a vector takes the length that the decoder gives")]
    // SAFETY: the decoder gives the length of the output that it has written from the start of the room on.
    unsafe {
        finish.in_place(first, baseline::decode::Blocks::<M, F>::new(Sse::<Baseline>::new()))
    }
}

/// The escape check of input of at most 32 bytes, with SSE2, which every x86 target this backend serves enables, so
/// that it inlines with no detection and no call.
#[target_feature(enable = "sse2")]
#[inline]
fn validate_short_sse2(bytes: &[u8]) -> Result<(), usize> {
    validator::validate_short(Sse::<Baseline>::new(), bytes)
}

/// The escape check of input of 33 to 63 bytes, with SSE2.
#[target_feature(enable = "sse2")]
fn validate_medium_sse2(bytes: &[u8]) -> Result<(), usize> {
    validator::validate_medium(Sse::<Baseline>::new(), bytes)
}

/// The class scan, with SSSE3.
#[target_feature(enable = "ssse3")]
fn find_stop_ssse3(hay: &[u8], ascii: AsciiBits, high: HighBytes) -> usize {
    stops::find_stop(Sse::<Shuffle>::new(), hay, ascii, high)
}

/// The class scan, with AVX2: thirty-two bytes at a time, and input shorter than that by words. The dispatch gives it
/// input of 32 bytes and more, and shorter input to the short scan, whose sixteen-byte kernel in the VEX form serves
/// it; switching at 32 bytes was never slower than either width alone (the x86 measurement of 2026-12-19).
#[target_feature(enable = "avx2,popcnt")]
fn find_stop_avx2(hay: &[u8], ascii: AsciiBits, high: HighBytes) -> usize {
    stops::find_stop(Avx2::new(), hay, ascii, high)
}

one_body! {
    /// The class scan of fewer than 32 bytes, with SSSE3.
    find_stop_short_ssse3: "ssse3",
    /// The class scan of fewer than 32 bytes, with the SSSE3 shuffle in the VEX form that AVX2 brings, which saves the
    /// register copies of the two-operand SSSE3 form: on an x86-64 core the sixteen-byte kernel took 7.4 ns in this
    /// form where the SSSE3 one took 9.5 ns, at 16 bytes (the x86 measurement of 2026-12-19).
    find_stop_short_avx2: "avx2,popcnt",
    fn(hay: &[u8], ascii: AsciiBits, high: HighBytes) -> usize {
        stops::find_stop_short(Sse::<Shuffle>::new(), hay, ascii, high)
    }
}

one_body! {
    /// [`find_stop_short_ssse3`] for [`find_stop_any`].
    find_stop_any_ssse3: "ssse3",
    /// [`find_stop_short_avx2`] for [`find_stop_any`].
    find_stop_any_avx2: "avx2,popcnt",
    fn(hay: &[u8], ascii: AsciiBits, high: HighBytes) -> usize {
        stops::find_stop_short(Sse::<Shuffle>::new(), hay, ascii, high)
    }
}

one_body! {
    /// The count of the bytes a class stops at among fewer than 32, with SSSE3.
    count_stops_short_ssse3: "ssse3",
    /// The count of the bytes a class stops at among fewer than 32, with AVX2, which also runs the SSSE3 shuffle, in
    /// its VEX form, and POPCNT.
    count_stops_short_avx2: "avx2,popcnt",
    fn(hay: &[u8], ascii: AsciiBits, high: HighBytes) -> usize {
        stops::count_stops_short(Sse::<Shuffle>::new(), hay, ascii, high)
    }
}

one_body! {
    /// The count of the bytes a class stops at, with SSSE3.
    count_stops_ssse3: "ssse3",
    /// The count of the bytes a class stops at, with SSSE3 and POPCNT, which counts a chunk's stops in one instruction.
    count_stops_ssse3_popcnt: "ssse3,popcnt",
    fn(hay: &[u8], class: &ScanClass) -> usize {
        stops::count_stops(Sse::<Shuffle>::new(), hay, class)
    }
}

/// The count of the bytes a class stops at, with AVX2.
#[target_feature(enable = "avx2,popcnt")]
fn count_stops_avx2(hay: &[u8], class: &ScanClass) -> usize {
    stops::count_stops(Avx2::new(), hay, class)
}

/// The check of the bytes that a class does not pass, with SSSE3.
#[target_feature(enable = "ssse3")]
fn members_ssse3(bytes: &[u8], class: &ScanClass) -> bool {
    validator::members(Sse::<Shuffle>::new(), Sse::<Shuffle>::new(), bytes, class)
}

/// The check of the bytes that a class does not pass, with AVX2.
#[target_feature(enable = "avx2,popcnt")]
fn members_avx2(bytes: &[u8], class: &ScanClass) -> bool {
    validator::members(Avx2::new(), Sse::<Shuffle>::new(), bytes, class)
}

/// The escaping kernel, with SSSE3: two vectors of sixteen bytes a step.
///
/// # Safety
///
/// As for [`encode`].
#[target_feature(enable = "ssse3")]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
unsafe fn encode_ssse3(src: &[u8], escapes: &Escapes, room: &mut Room<'_>, fits: bool) -> (usize, usize) {
    // SAFETY: the caller's promise is the same.
    unsafe { encoder::encode(Pair::new(Sse::<Shuffle>::new()), src, escapes, room, fits) }
}

/// The escaping kernel, with AVX2.
///
/// # Safety
///
/// As for [`encode`].
#[target_feature(enable = "avx2,popcnt")]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
unsafe fn encode_avx2(src: &[u8], escapes: &Escapes, room: &mut Room<'_>, fits: bool) -> (usize, usize) {
    // SAFETY: the caller's promise is the same.
    unsafe { encoder::encode(Avx2::new(), src, escapes, room, fits) }
}

/// The escape check of input of 33 to 63 bytes, with AVX2: two vectors that overlap.
#[target_feature(enable = "avx2,popcnt")]
fn validate_medium_avx2(bytes: &[u8]) -> Result<(), usize> {
    validator::validate_medium(Avx2::new(), bytes)
}

/// The escape check, with AVX2.
#[target_feature(enable = "avx2,popcnt")]
fn validate_avx2(bytes: &[u8]) -> Result<(), usize> {
    validator::validate(Avx2::new(), bytes)
}

/// The decoding of input that fits `N` sixteens and is shorter than 64 bytes, with SSSE3.
#[target_feature(enable = "ssse3")]
fn decode_small_ssse3<M: Mode, F: Stored, const N: usize>(finish: F) -> F::Answer {
    decoder::decode_small::<_, M, F, N>(Sse::<Shuffle>::new(), finish)
}

/// The decoding of input that fits `N` sixteens and is shorter than 64 bytes, with AVX2: on 32 lanes, and what takes
/// sixteen of them in the VEX form that AVX2 brings.
#[target_feature(enable = "avx2,popcnt")]
fn decode_small_avx2<M: Mode, F: Stored, const N: usize>(finish: F) -> F::Answer {
    decoder::decode_small::<_, M, F, N>(Avx2::new(), finish)
}

/// The decoding of input of 64 bytes or more, with SSSE3.
#[target_feature(enable = "ssse3")]
fn decode_long_ssse3<M: Mode, F: Stored>(finish: F, first: usize) -> F::Answer {
    decoder::decode_long::<_, M, F>(Pair::new(Sse::<Shuffle>::new()), finish, first)
}

/// The decoding of input of 64 bytes or more, with AVX2, as [`decode_small_avx2`] does it.
#[target_feature(enable = "avx2,popcnt")]
fn decode_long_avx2<M: Mode, F: Stored>(finish: F, first: usize) -> F::Answer {
    decoder::decode_long::<_, M, F>(Avx2::new(), finish, first)
}

one_body! {
    /// The mask of the bytes a class stops at among fewer than 32, with SSSE3.
    stops_short_ssse3: "ssse3",
    /// The mask of the bytes a class stops at among fewer than 32, in the VEX form that AVX2 brings.
    stops_short_avx2: "avx2,popcnt",
    fn(hay: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
        stops::stops_short(Sse::<Shuffle>::new(), hay, ascii, high)
    }
}

one_body! {
    /// [`stops_short_ssse3`] for [`stops_short`].
    stops_any_ssse3: "ssse3",
    /// [`stops_short_avx2`] for [`stops_short`].
    stops_any_avx2: "avx2,popcnt",
    fn(hay: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
        stops::stops_short(Sse::<Shuffle>::new(), hay, ascii, high)
    }
}

/// The mask of the bytes a class stops at among 32 to 63, with SSSE3.
#[target_feature(enable = "ssse3")]
fn stops_medium_ssse3(hay: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    stops::stops_medium(Sse::<Shuffle>::new(), hay, ascii, high)
}

/// The mask of the bytes a class stops at among 32 to 63, with AVX2.
#[target_feature(enable = "avx2,popcnt")]
fn stops_medium_avx2(hay: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    stops::stops_medium(Avx2::new(), hay, ascii, high)
}

/// [`stops_short_avx2`] that also copies the input to `out`, which comes without a length, so that every argument goes
/// in a register.
///
/// # Safety
///
/// As many bytes as `hay` has can be written at `out`, and they are borrowed for this call.
#[target_feature(enable = "avx2,popcnt")]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
unsafe fn copy_short_avx2(hay: &[u8], ascii: AsciiBits, high: HighBytes, out: *mut u8) -> u64 {
    // SAFETY: the caller says so.
    let out = unsafe { slice::from_raw_parts_mut(out.cast::<MaybeUninit<u8>>(), hay.len()) };
    if hay.len() >= 16 {
        sink::copy_ends::<_, 16>(out, initialised(hay));
    } else {
        sink::copy_short(out, initialised(hay));
    }
    if hay.len() < 4 {
        stops_of_few_avx2(hay, ascii, high)
    } else {
        stops::stops_short(Sse::<Shuffle>::new(), hay, ascii, high)
    }
}

/// [`stops_short_avx2`] of fewer than four bytes: a test of the only byte, or one vector, and a loop only where a byte
/// stops.
#[target_feature(enable = "avx2,popcnt")]
#[inline]
fn stops_of_few_avx2(hay: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    if let [byte] = hay {
        return u64::from(!ascii.passes(*byte, high));
    }
    let token = Sse::<Shuffle>::new();
    let (Some(&first), Some(&middle), Some(&last)) = (hay.first(), hay.get(hay.len() / 2), hay.last()) else {
        return 0;
    };
    // The first, the middle and the last of three bytes or fewer are all of them.
    let word = u64::from(u32::from_le_bytes([first, middle, last, last]));
    let word = word << 32 | word;
    let (lo, hi) = token.tables(ascii);
    if stops::kept(token.words(word, word), lo, hi, high).all() {
        0
    } else {
        scalar::stops_of_few(hay, ascii, high)
    }
}

/// [`stops_medium_avx2`] that also copies the input to `out`.
///
/// # Safety
///
/// As for [`copy_short_avx2`].
#[target_feature(enable = "avx2,popcnt")]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
unsafe fn copy_medium_avx2(hay: &[u8], ascii: AsciiBits, high: HighBytes, out: *mut u8) -> u64 {
    // SAFETY: the caller says so.
    let out = unsafe { slice::from_raw_parts_mut(out.cast::<MaybeUninit<u8>>(), hay.len()) };
    sink::copy_ends::<_, 32>(out, initialised(hay));
    stops::stops_medium(Avx2::new(), hay, ascii, high)
}

/// The escaping of input that fills `N` sixteens into an array, with SSSE3.
#[target_feature(enable = "ssse3")]
fn escape_small_ssse3<const N: usize, const ROOM: usize>(src: &[u8], stops: u64, spelling: Spelling, out: Slot<'_, ROOM>) -> usize {
    encoder::escape_small::<_, N, ROOM>(Pair::new(Sse::<Shuffle>::new()), src, stops, spelling, out)
}

/// The escaping of input that fills `N` sixteens into an array, with AVX2.
#[target_feature(enable = "avx2,popcnt")]
fn escape_small_avx2<const N: usize, const ROOM: usize>(src: &[u8], stops: u64, spelling: Spelling, out: Slot<'_, ROOM>) -> usize {
    encoder::escape_small::<_, N, ROOM>(Avx2::new(), src, stops, spelling, out)
}

/// The escaping of at most sixteen bytes into a new vector, with SSSE3.
#[cfg(feature = "alloc")]
#[target_feature(enable = "ssse3")]
fn escape_one_ssse3(src: &[u8], stops: u64, spelling: Spelling) -> Vec<u8> {
    encoder::escape_one(Pair::new(Sse::<Shuffle>::new()), src, stops, spelling)
}

/// The escaping of at most sixteen bytes into a new vector, with AVX2.
#[cfg(feature = "alloc")]
#[target_feature(enable = "avx2,popcnt")]
fn escape_one_avx2(src: &[u8], stops: u64, spelling: Spelling) -> Vec<u8> {
    encoder::escape_one(Avx2::new(), src, stops, spelling)
}

/// The escaping of 17 to 63 bytes into a new vector, with SSSE3.
#[cfg(feature = "alloc")]
#[target_feature(enable = "ssse3")]
fn escape_more_ssse3(src: &[u8], stops: u64, spelling: Spelling) -> Vec<u8> {
    encoder::escape_more(Pair::new(Sse::<Shuffle>::new()), src, stops, spelling)
}

/// The escaping of 17 to 63 bytes into a new vector, with AVX2.
#[cfg(feature = "alloc")]
#[target_feature(enable = "avx2,popcnt")]
fn escape_more_avx2(src: &[u8], stops: u64, spelling: Spelling) -> Vec<u8> {
    encoder::escape_more(Avx2::new(), src, stops, spelling)
}

/// The SSE2 level, which every CPU of this backend runs.
#[derive(Clone, Copy)]
struct WithSse2;

#[expect(clippy::unused_self, reason = "a level is a value, as the others are, whose values are a proof")]
impl WithSse2 {
    /// [`stops_small`] at this level.
    #[inline(always)]
    fn stops_small(self, src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
        feature_call!(stops_small_sse2(src, ascii, high))
    }

    /// [`escape_small`] at this level.
    #[inline(always)]
    fn escape_small<const N: usize, const ROOM: usize>(self, src: &[u8], stops: u64, spelling: Spelling, out: Slot<'_, ROOM>) -> usize {
        match N {
            1 => feature_call!(escape_small_sse2::<16, ROOM>(src, stops, spelling, out)),
            2 => feature_call!(escape_small_sse2::<32, ROOM>(src, stops, spelling, out)),
            3 => feature_call!(escape_small_sse2::<48, ROOM>(src, stops, spelling, out)),
            _ => feature_call!(escape_small_sse2::<64, ROOM>(src, stops, spelling, out)),
        }
    }

    /// [`escape_to_vec`] at this level.
    #[cfg(feature = "alloc")]
    #[inline(always)]
    fn escape_to_vec(self, src: &[u8], stops: u64, spelling: Spelling) -> Vec<u8> {
        feature_call!(escape_to_vec_sse2(src, stops, spelling))
    }

    /// [`decode_small`] at this level.
    #[inline(always)]
    fn decode_small<M: Mode, F: Stored>(self, finish: F) -> F::Answer {
        match finish.src().len() {
            0..=16 => feature_call!(decode_small_sse2::<M, F, 16, 32>(finish)),
            17..=32 => feature_call!(decode_small_sse2::<M, F, 32, 64>(finish)),
            _ => feature_call!(decode_small_sse2::<M, F, 64, 128>(finish)),
        }
    }

    /// [`decode_long`] at this level.
    #[inline(always)]
    fn decode_long<M: Mode, F: Stored>(self, finish: F, first: usize) -> F::Answer {
        feature_call!(decode_long_sse2::<M, F>(finish, first))
    }
}

/// The SSSE3 level, whose value is the proof that the CPU runs it.
#[derive(Clone, Copy)]
struct WithSsse3;

#[expect(clippy::unused_self, reason = "the value is the proof of the CPU's level, on which every method relies")]
impl WithSsse3 {
    /// [`stops_small`] at this level.
    #[inline(always)]
    fn stops_small(self, src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
        if src.len() < 32 {
            feature_call!(stops_short_ssse3(src, ascii, high))
        } else {
            feature_call!(stops_medium_ssse3(src, ascii, high))
        }
    }

    /// [`escape_small`] at this level.
    #[inline(always)]
    fn escape_small<const N: usize, const ROOM: usize>(self, src: &[u8], stops: u64, spelling: Spelling, out: Slot<'_, ROOM>) -> usize {
        feature_call!(escape_small_ssse3::<N, ROOM>(src, stops, spelling, out))
    }

    /// [`escape_to_vec`] at this level.
    #[cfg(feature = "alloc")]
    #[inline(always)]
    fn escape_to_vec(self, src: &[u8], stops: u64, spelling: Spelling) -> Vec<u8> {
        if src.len() <= 16 {
            feature_call!(escape_one_ssse3(src, stops, spelling))
        } else {
            feature_call!(escape_more_ssse3(src, stops, spelling))
        }
    }

    /// [`decode_small`] at this level.
    #[inline(always)]
    fn decode_small<M: Mode, F: Stored>(self, finish: F) -> F::Answer {
        match finish.src().len() {
            0..=16 => feature_call!(decode_small_ssse3::<M, F, 1>(finish)),
            17..=32 => feature_call!(decode_small_ssse3::<M, F, 2>(finish)),
            _ => feature_call!(decode_small_ssse3::<M, F, 4>(finish)),
        }
    }

    /// [`decode_long`] at this level.
    #[inline(always)]
    fn decode_long<M: Mode, F: Stored>(self, finish: F, first: usize) -> F::Answer {
        feature_call!(decode_long_ssse3::<M, F>(finish, first))
    }
}

/// The AVX2 level, whose value is the proof that the CPU runs it.
#[derive(Clone, Copy)]
struct WithAvx2;

impl WithAvx2 {
    /// The level, when the CPU is known to run it. `None` says no more than that: before the first detection too.
    ///
    /// The operations that are inlined at their callers ask this, one load and one compare, and leave everything else,
    /// the detection included, to one function out of line. A detection at the call site would rejoin the way of the
    /// known level there, and what lives across it would cost every call its registers.
    #[inline(always)]
    fn known() -> Option<WithAvx2> {
        known_avx2().then_some(WithAvx2)
    }
}

#[expect(clippy::unused_self, reason = "the value is the proof of the CPU's level, on which every method relies")]
impl WithAvx2 {
    /// [`stops_small`] at this level.
    #[inline(always)]
    fn stops_small(self, src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
        if src.len() < 32 {
            feature_call!(stops_short_avx2(src, ascii, high))
        } else {
            feature_call!(stops_medium_avx2(src, ascii, high))
        }
    }

    /// [`escape_small`] at this level.
    #[inline(always)]
    fn escape_small<const N: usize, const ROOM: usize>(self, src: &[u8], stops: u64, spelling: Spelling, out: Slot<'_, ROOM>) -> usize {
        feature_call!(escape_small_avx2::<N, ROOM>(src, stops, spelling, out))
    }

    /// [`escape_to_vec`] at this level.
    #[cfg(feature = "alloc")]
    #[inline(always)]
    fn escape_to_vec(self, src: &[u8], stops: u64, spelling: Spelling) -> Vec<u8> {
        if src.len() <= 16 {
            feature_call!(escape_one_avx2(src, stops, spelling))
        } else {
            feature_call!(escape_more_avx2(src, stops, spelling))
        }
    }

    /// [`decode_small`] at this level.
    #[inline(always)]
    fn decode_small<M: Mode, F: Stored>(self, finish: F) -> F::Answer {
        match finish.src().len() {
            0..=16 => feature_call!(decode_small_avx2::<M, F, 1>(finish)),
            17..=32 => feature_call!(decode_small_avx2::<M, F, 2>(finish)),
            _ => feature_call!(decode_small_avx2::<M, F, 4>(finish)),
        }
    }

    /// [`decode_long`] at this level.
    #[inline(always)]
    fn decode_long<M: Mode, F: Stored>(self, finish: F, first: usize) -> F::Answer {
        feature_call!(decode_long_avx2::<M, F>(finish, first))
    }
}

/// Whether `bytes`, at most 32 of them, hold nothing that decoding in mode `M` stops at, with SSE2.
///
/// Four to fifteen bytes take one way, as in [`surely_valid`], but in a field of a form. The splitter of the form has
/// read that one already, and two more loads then cost more than they save.
#[target_feature(enable = "sse2")]
#[inline]
fn nothing_to_decode_sse2<M: Mode>(bytes: &[u8]) -> bool {
    decoder::nothing_to_decode::<_, M>(Sse::<Baseline>::new(), bytes, !M::STRICT, !M::PLUS)
}

/// Whether `bytes`, at most 32 of them, hold nothing that decoding in mode `M` stops at, with SSE2 at every level.
#[inline]
pub(crate) fn nothing_to_decode<M: Mode>(bytes: &[u8]) -> bool {
    feature_call!(nothing_to_decode_sse2::<M>(bytes))
}

/// Whether the escapes of `bytes`, at most 32 of them, are known to be valid without the full check.
#[target_feature(enable = "sse2")]
#[inline]
fn surely_valid_sse2(bytes: &[u8]) -> bool {
    validator::surely_valid(Sse::<Baseline>::new(), bytes, true)
}

/// Whether the escapes of `bytes`, at most 32 of them, are known to be valid without the full check. The target enables
/// the feature.
#[inline]
pub(crate) fn surely_valid(bytes: &[u8]) -> bool {
    feature_call!(surely_valid_sse2(bytes))
}

/// The marks of the first 64 bytes of the form `rest`, for its splitter, with SSE2.
#[cfg(feature = "alloc")]
#[target_feature(enable = "sse2")]
fn split_window_sse2(rest: &[u8]) -> Splitter {
    split::window(Sse::<Baseline>::new(), rest)
}

/// The marks of the first 64 bytes of the form `rest`, for its splitter, with SSE2 at every level, so that no
/// level is checked for a kernel this small. The target enables the feature. Out of line: one call serves every pair of
/// the window, and the kernel stays out of each loop over the pairs of a form.
#[cfg(feature = "alloc")]
#[inline(never)]
pub(crate) fn split_window(rest: &[u8]) -> Splitter {
    feature_call!(split_window_sse2(rest))
}

/// Decodes the input of `finish`, shorter than 64 bytes, in mode `M`, in one call at every level.
#[inline(always)]
pub(crate) fn decode_small<M: Mode, F: Stored>(finish: F) -> F::Answer {
    with_avx512!(return decode_small_avx512::<M, F>(finish));
    match level() {
        Level::Avx2 => WithAvx2.decode_small::<M, F>(finish),
        Level::Ssse3 => WithSsse3.decode_small::<M, F>(finish),
        Level::Sse2 => WithSse2.decode_small::<M, F>(finish),
    }
}

/// Decodes `src`, shorter than 64 bytes, in mode `M`: with one call from here on a CPU known to run the AVX2 level, and
/// by the mode's function out of line otherwise.
///
/// A function that answers through memory cannot end in a jump to another on x86-64, so a call of the dispatch and a
/// call from there to the kernel take a frame each. The commonest case then skips one.
#[cfg(feature = "alloc")]
#[inline(always)]
pub(crate) fn decode_here<M: DecodeWhole>(src: &[u8]) -> M::Answer<'_> {
    with_avx512!(return decode_small_avx512::<M, _>(Whole::new(src)));
    match WithAvx2::known() {
        Some(avx2) => avx2.decode_small::<M, _>(Whole::new(src)),
        None => M::small(src),
    }
}

/// Decodes the input of `finish`, 64 bytes or more, in which nothing changes before `first`, in mode `M`, in one call at
/// every level.
#[inline(always)]
pub(crate) fn decode_long<M: Mode, F: Stored>(finish: F, first: usize) -> F::Answer {
    with_avx512! {
        let finish = if avx512() {
            let decoder = |src: &[u8], room: &mut Room<'_>| feature_call!(decode_avx512::<M>(src, room));
            #[expect(unsafe_code, reason = "a vector takes the length that the decoder gives")]
            // SAFETY: the decoder gives the length of the output that it has written from the start of the room on.
            let answer = unsafe { finish.in_place(first, decoder) };
            return answer;
        } else {
            finish
        };
    }
    match level() {
        Level::Avx2 => WithAvx2.decode_long::<M, F>(finish, first),
        Level::Ssse3 => WithSsse3.decode_long::<M, F>(finish, first),
        Level::Sse2 => WithSse2.decode_long::<M, F>(finish, first),
    }
}

/// The bytes of `src`, shorter than 64 bytes, that the class of the ASCII bytes `ascii` and the treatment `high` of
/// non-ASCII bytes does not pass, as one bit each: with one call from here on a CPU known to run the AVX2 level, and by
/// [`stops_small_elsewhere`] otherwise.
#[inline(always)]
pub(crate) fn stops_small(src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    if src.len() < 4 {
        return stops_of_fewest(src, ascii, high);
    }
    with_avx512!(return stops_small_avx512(src, ascii, high));
    match WithAvx2::known() {
        Some(avx2) => avx2.stops_small(src, ascii, high),
        None => stops_small_elsewhere(src, ascii, high),
    }
}

/// Copies `src`, shorter than 64 bytes, to the start of `room` and gives what [`stops_small`] gives for it, with one
/// call. `None`, with nothing written, where `room` is shorter or the CPU is not known to run the AVX2 level.
#[inline(always)]
pub(crate) fn copy_small(src: &[u8], ascii: AsciiBits, high: HighBytes, room: &mut Room<'_>) -> Option<u64> {
    if src.len() > room.len() {
        return None;
    }
    let WithAvx2 = WithAvx2::known()?;
    let out = room.start();
    #[expect(unsafe_code, reason = "kernels that write through a pointer")]
    // SAFETY: the CPU runs the AVX2 level. The room, borrowed here, has as many bytes as `src` from `out` on, and the
    // kernels write initialised bytes.
    let stops = unsafe {
        if src.len() < 32 {
            copy_short_avx2(src, ascii, high, out)
        } else {
            copy_medium_avx2(src, ascii, high, out)
        }
    };
    Some(stops)
}

/// [`stops_small`] of fewer than four bytes, which fill no vector and so need no level of the CPU. Out of line, since a
/// loop over bytes takes registers from the caller that longer input needs.
#[inline(never)]
fn stops_of_fewest(src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    scalar::stops_of_few(src, ascii, high)
}

/// [`stops_small`] of fewer than 32 bytes for a class that no caller has as a constant.
///
/// Its kernels are functions of their own. Those of `stops_small` then have only callers with the class of their
/// encoder, and where a program has one such class, the compiler builds it into them.
pub(crate) fn stops_short(src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    with_avx512!(return stops_small_avx512(src, ascii, high));
    match level() {
        Level::Avx2 => feature_call!(stops_any_avx2(src, ascii, high)),
        Level::Ssse3 => feature_call!(stops_any_ssse3(src, ascii, high)),
        Level::Sse2 => WithSse2.stops_small(src, ascii, high),
    }
}

/// [`stops_small`] at every level.
#[inline(never)]
fn stops_small_elsewhere(src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    match level() {
        Level::Avx2 => WithAvx2.stops_small(src, ascii, high),
        Level::Ssse3 => WithSsse3.stops_small(src, ascii, high),
        Level::Sse2 => WithSse2.stops_small(src, ascii, high),
    }
}

/// Escapes the bytes of `src`, which fills `N` sixteens and has fewer than 64 bytes, that `stops` marks, as `spelling`
/// says, into `out`, and returns the length of the output.
pub(crate) fn escape_small<const N: usize, const ROOM: usize>(src: &[u8], stops: u64, _ascii: AsciiBits, spelling: Spelling, out: Slot<'_, ROOM>) -> usize {
    with_avx512!(return escape_small_avx512(src, stops, spelling, out));
    match level() {
        Level::Avx2 => WithAvx2.escape_small::<N, ROOM>(src, stops, spelling, out),
        Level::Ssse3 => WithSsse3.escape_small::<N, ROOM>(src, stops, spelling, out),
        Level::Sse2 => WithSse2.escape_small::<N, ROOM>(src, stops, spelling, out),
    }
}

/// Escapes the bytes of `src`, shorter than 64 bytes, that `stops` marks, as `spelling` says, into a new vector: with
/// one call from here on a CPU known to run the AVX2 level, and by [`escape_to_vec_elsewhere`] otherwise.
#[cfg(feature = "alloc")]
#[inline(always)]
pub(crate) fn escape_to_vec(src: &[u8], stops: u64, _ascii: AsciiBits, spelling: Spelling) -> Vec<u8> {
    match WithAvx2::known() {
        Some(avx2) => avx2.escape_to_vec(src, stops, spelling),
        None => escape_to_vec_elsewhere(src, stops, spelling),
    }
}

/// [`escape_to_vec`] at every level, as [`escape_small`] does it.
#[cfg(feature = "alloc")]
#[inline(never)]
fn escape_to_vec_elsewhere(src: &[u8], stops: u64, spelling: Spelling) -> Vec<u8> {
    match level() {
        Level::Avx2 => WithAvx2.escape_to_vec(src, stops, spelling),
        Level::Ssse3 => WithSsse3.escape_to_vec(src, stops, spelling),
        Level::Sse2 => WithSse2.escape_to_vec(src, stops, spelling),
    }
}

/// The position of the first byte of `hay` that `class` does not pass, or the length of `hay`.
///
/// The class goes on by value. In memory it is two words, and a kernel that loads them as one vector waits until both
/// stores are done, which costs more cycles than two vectors of the scan.
#[inline]
pub(crate) fn find_stop(hay: &[u8], class: &ScanClass) -> usize {
    with_avx512!(return find_stop_avx512(hay, class));
    match WithAvx2::known() {
        Some(_) => feature_call!(find_stop_avx2(hay, class.ascii(), class.high())),
        None => find_stop_elsewhere(hay, class.ascii(), class.high()),
    }
}

/// [`find_stop`] at every level.
#[inline(never)]
fn find_stop_elsewhere(hay: &[u8], ascii: AsciiBits, high: HighBytes) -> usize {
    match level() {
        Level::Avx2 => feature_call!(find_stop_avx2(hay, ascii, high)),
        Level::Ssse3 => feature_call!(find_stop_ssse3(hay, ascii, high)),
        Level::Sse2 => feature_call!(find_stop_sse2(hay, &ScanClass::from_ascii(ascii, high))),
    }
}

/// The position of the first byte of `hay`, shorter than 32 bytes, that `class` does not pass, or the length of `hay`:
/// with one call from here on a CPU known to run the AVX2 level, and by [`find_stop_short_elsewhere`] otherwise.
///
/// The class goes by value, two words and a flag in registers, so that a caller whose class is a constant need not store
/// it for the call.
#[inline]
pub(crate) fn find_stop_short(hay: &[u8], class: &ScanClass) -> usize {
    with_avx512!(return find_stop_avx512(hay, class));
    match WithAvx2::known() {
        Some(_) => feature_call!(find_stop_short_avx2(hay, class.ascii(), class.high())),
        None => find_stop_short_elsewhere(hay, class.ascii(), class.high()),
    }
}

/// [`find_stop_short`] for a class that no caller has as a constant, by kernels of its own for the reason that
/// [`stops_short`] gives.
pub(crate) fn find_stop_any(hay: &[u8], class: &ScanClass) -> usize {
    with_avx512!(return find_stop_avx512(hay, class));
    match level() {
        Level::Avx2 => feature_call!(find_stop_any_avx2(hay, class.ascii(), class.high())),
        Level::Ssse3 => feature_call!(find_stop_any_ssse3(hay, class.ascii(), class.high())),
        Level::Sse2 => feature_call!(find_stop_sse2(hay, class)),
    }
}

/// [`find_stop_short`] at every level.
#[inline(never)]
fn find_stop_short_elsewhere(hay: &[u8], ascii: AsciiBits, high: HighBytes) -> usize {
    match level() {
        Level::Avx2 => feature_call!(find_stop_short_avx2(hay, ascii, high)),
        Level::Ssse3 => feature_call!(find_stop_short_ssse3(hay, ascii, high)),
        Level::Sse2 => feature_call!(find_stop_sse2(hay, &ScanClass::from_ascii(ascii, high))),
    }
}

/// The number of bytes of `hay`, shorter than 32 bytes, that `class` does not pass: with one call from here on a CPU
/// known to run the AVX2 level, and by [`count_stops_short_elsewhere`] otherwise. The class goes by value, as the short class
/// scan's does.
#[inline]
pub(crate) fn count_stops_short(hay: &[u8], class: &ScanClass) -> usize {
    with_avx512!(return count_stops_avx512(hay, class));
    match WithAvx2::known() {
        Some(_) => feature_call!(count_stops_short_avx2(hay, class.ascii(), class.high())),
        None => count_stops_short_elsewhere(hay, class.ascii(), class.high()),
    }
}

/// [`count_stops_short`] at every level.
#[inline(never)]
fn count_stops_short_elsewhere(hay: &[u8], ascii: AsciiBits, high: HighBytes) -> usize {
    match level() {
        Level::Avx2 => feature_call!(count_stops_short_avx2(hay, ascii, high)),
        Level::Ssse3 => feature_call!(count_stops_short_ssse3(hay, ascii, high)),
        Level::Sse2 => WithSse2.stops_small(hay, ascii, high).count_ones() as usize,
    }
}

/// The number of bytes of `hay` that `class` does not pass.
pub(crate) fn count_stops(hay: &[u8], class: &ScanClass) -> usize {
    with_avx512!(return count_stops_avx512(hay, class));
    match level() {
        Level::Avx2 => feature_call!(count_stops_avx2(hay, class)),
        Level::Ssse3 if popcnt() => feature_call!(count_stops_ssse3_popcnt(hay, class)),
        Level::Ssse3 => feature_call!(count_stops_ssse3(hay, class)),
        Level::Sse2 => feature_call!(count_stops_sse2(hay, class)),
    }
}

/// Escapes `src`, 32 bytes or more, into `room` as `escapes` says, and returns how many bytes it read and wrote. With `fits`
/// the vectors ask at no step whether there is room.
///
/// # Safety
///
/// `fits` is false, or the output of `src` and [`SLACK`](crate::scan::room::SLACK) bytes more fit `room`.
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
pub(crate) unsafe fn encode(src: &[u8], escapes: &Escapes, room: &mut Room<'_>, fits: bool) -> (usize, usize) {
    with_avx512!(return encode_avx512(src, escapes, room, fits));
    match level() {
        // SAFETY: the CPU runs the level, as the module documentation says, and the caller's promise is the same.
        Level::Avx2 => unsafe { encode_avx2(src, escapes, room, fits) },
        // SAFETY: as above.
        Level::Ssse3 => unsafe { encode_ssse3(src, escapes, room, fits) },
        // SAFETY: as above.
        Level::Sse2 => unsafe { encode_sse2(src, escapes, room, fits) },
    }
}

/// Checks that every `%` of `bytes`, at most 32 of them, starts an escape, with SSE2 at every level.
#[inline]
pub(crate) fn validate_short(bytes: &[u8]) -> Result<(), usize> {
    with_avx512!(return validate_avx512(bytes));
    feature_call!(validate_short_sse2(bytes))
}

/// Checks that every `%` of `bytes`, 33 to 63 of them, starts an escape, with AVX2 or SSE2.
pub(crate) fn validate_medium(bytes: &[u8]) -> Result<(), usize> {
    with_avx512!(return validate_avx512(bytes));
    match level() {
        Level::Avx2 => feature_call!(validate_medium_avx2(bytes)),
        Level::Ssse3 | Level::Sse2 => feature_call!(validate_medium_sse2(bytes)),
    }
}

/// Whether every byte of `bytes` that `class` does not pass is known to belong to an escape. SSE2 has no lookup of a
/// class, and so knows of none.
#[inline(never)]
pub(crate) fn members(bytes: &[u8], class: &ScanClass) -> bool {
    match level() {
        Level::Avx2 => feature_call!(members_avx2(bytes, class)),
        Level::Ssse3 => feature_call!(members_ssse3(bytes, class)),
        Level::Sse2 => false,
    }
}

/// Checks that every `%` of `bytes` starts an escape.
pub(crate) fn validate(bytes: &[u8]) -> Result<(), usize> {
    with_avx512!(return validate_avx512(bytes));
    match level() {
        Level::Avx2 => feature_call!(validate_avx2(bytes)),
        Level::Ssse3 | Level::Sse2 => feature_call!(validate_sse2(bytes)),
    }
}
