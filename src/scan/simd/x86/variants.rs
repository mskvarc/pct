//! Each x86 level as its own entry point, for the tests and the fuzz targets that compare backends.

#[cfg(feature = "alloc")]
use crate::Error;
use crate::scan::{
    Room,
    SMALL,
    backends::{CountStops, Decode, Encode, EncodeShort, FindStop, Members, Validate, Variants, fits, into_slices, short_check, spelled_small},
    finish::Slice,
    mode::Mode,
    room_for,
    simd::{
        decoder::Stored,
        x86::{
            WithAvx2,
            WithSse2,
            WithSsse3,
            count_stops_avx2,
            count_stops_short,
            count_stops_short_avx2,
            count_stops_short_ssse3,
            count_stops_sse2,
            count_stops_ssse3,
            count_stops_ssse3_popcnt,
            encode_avx2,
            encode_sse2,
            encode_ssse3,
            find_stop_avx2,
            find_stop_short,
            find_stop_short_avx2,
            find_stop_short_ssse3,
            find_stop_sse2,
            find_stop_ssse3,
            members_avx2,
            members_ssse3,
            validate,
            validate_avx2,
            validate_medium,
            validate_medium_sse2,
            validate_short,
            validate_sse2,
        },
    },
};
#[cfg(feature = "alloc")]
use crate::scan::{
    backends::{EscapeToVec, spelled_vector, whole},
    whole::Whole,
};
#[cfg(feature = "alloc")]
use alloc::borrow::Cow;
use alloc::vec::Vec;
with_avx512! {
    use crate::scan::simd::x86::avx512::{
        avx512,
        count_stops_avx512,
        decode_avx512,
        encode_avx512,
        escape_small_avx512,
        find_stop_avx512,
        stops_small_avx512,
        validate_avx512,
    };
}

/// Each x86 instruction-set level as its own entry point, for the tests and fuzz targets that compare backends: the
/// levels the CPU may lack are listed only when it has them. The short kernels are called below four bytes too, which
/// they leave to the scalar loops themselves.
pub(crate) fn variants() -> Variants {
    let ssse3 = std::is_x86_feature_detected!("ssse3");
    let popcnt = std::is_x86_feature_detected!("popcnt");
    let avx2 = std::is_x86_feature_detected!("avx2") && popcnt;
    let find_stops: [(&str, bool, FindStop); 3] = [
        ("sse2", true, |hay, class| feature_call!(find_stop_sse2(hay, class))),
        ("ssse3", ssse3, |hay, class| feature_call!(find_stop_ssse3(hay, class.ascii(), class.high()))),
        ("avx2", avx2, |hay, class| feature_call!(find_stop_avx2(hay, class.ascii(), class.high()))),
    ];
    let find_stop_shorts: [(&str, bool, FindStop); 3] = [
        ("ssse3", ssse3, |hay, class| {
            feature_call!(find_stop_short_ssse3(hay, class.ascii(), class.high()))
        }),
        ("avx2", avx2, |hay, class| feature_call!(find_stop_short_avx2(hay, class.ascii(), class.high()))),
        ("x86", true, find_stop_short),
    ];
    let count_stop_shorts: [(&str, bool, CountStops); 3] = [
        ("ssse3", ssse3, |hay, class| {
            feature_call!(count_stops_short_ssse3(hay, class.ascii(), class.high()))
        }),
        ("avx2", avx2, |hay, class| {
            feature_call!(count_stops_short_avx2(hay, class.ascii(), class.high()))
        }),
        ("x86", true, count_stops_short),
    ];
    let count_stops: [(&str, bool, CountStops); 4] = [
        ("sse2", true, |hay, class| feature_call!(count_stops_sse2(hay, class))),
        ("ssse3", ssse3, |hay, class| feature_call!(count_stops_ssse3(hay, class))),
        ("ssse3_popcnt", ssse3 && popcnt, |hay, class| {
            feature_call!(count_stops_ssse3_popcnt(hay, class))
        }),
        ("avx2", avx2, |hay, class| feature_call!(count_stops_avx2(hay, class))),
    ];
    let encodes: [(&str, bool, Encode); 3] = [
        ("sse2", true, |src, escapes, room| {
            let fits = fits(src, escapes, room);
            #[expect(unsafe_code, reason = "calls a kernel compiled with a target feature, which writes through a pointer")]
            // SAFETY: every CPU of this backend has SSE2, and `fits` says that the output and the slack fit.
            unsafe {
                encode_sse2(src, escapes, room, fits)
            }
        }),
        ("ssse3", ssse3, |src, escapes, room| {
            let fits = fits(src, escapes, room);
            #[expect(unsafe_code, reason = "calls a kernel compiled with a target feature, which writes through a pointer")]
            // SAFETY: the entry is kept where the CPU has SSSE3, and `fits` says that the output and the slack fit.
            unsafe {
                encode_ssse3(src, escapes, room, fits)
            }
        }),
        ("avx2", avx2, |src, escapes, room| {
            let fits = fits(src, escapes, room);
            #[expect(unsafe_code, reason = "calls a kernel compiled with a target feature, which writes through a pointer")]
            // SAFETY: the entry is kept where the CPU has AVX2, and `fits` says that the output and the slack fit.
            unsafe {
                encode_avx2(src, escapes, room, fits)
            }
        }),
    ];
    let validates: [(&str, bool, Validate); 5] = [
        ("sse2_short", true, |bytes| short_check(validate_short, validate_medium, bytes)),
        ("sse2", true, |bytes| feature_call!(validate_sse2(bytes))),
        ("sse2_medium", true, |bytes| {
            short_check(validate_short, |bytes| feature_call!(validate_medium_sse2(bytes)), bytes)
        }),
        ("avx2", avx2, |bytes| feature_call!(validate_avx2(bytes))),
        ("x86", true, validate),
    ];
    let members: [(&str, bool, Members); 2] = [
        ("ssse3", ssse3, |bytes, class| feature_call!(members_ssse3(bytes, class))),
        ("avx2", avx2, |bytes, class| feature_call!(members_avx2(bytes, class))),
    ];
    with_avx512! {
        let (find_stops, find_stop_shorts, count_stop_shorts, count_stops, encodes, validates) = {
            let has = avx512();
            let find: FindStop = |hay, class| feature_call!(find_stop_avx512(hay, class));
            let count: CountStops = |hay, class| feature_call!(count_stops_avx512(hay, class));
            (
                find_stops.into_iter().chain([("avx512", has, find)]).collect::<Vec<_>>(),
                find_stop_shorts.into_iter().chain([("avx512", has, find)]).collect::<Vec<_>>(),
                count_stop_shorts.into_iter().chain([("avx512", has, count)]).collect::<Vec<_>>(),
                count_stops.into_iter().chain([("avx512", has, count)]).collect::<Vec<_>>(),
                encodes.into_iter().chain([("avx512", has, (|src, escapes, room| {
                    let fits = fits(src, escapes, room);
                    feature_call!(encode_avx512(src, escapes, room, fits))
                }) as Encode)]).collect::<Vec<_>>(),
                validates.into_iter().chain([("avx512", has, (|bytes| feature_call!(validate_avx512(bytes))) as Validate)]).collect::<Vec<_>>(),
            )
        };
    }
    Variants {
        find_stops: detected(&find_stops),
        find_stop_shorts: detected(&find_stop_shorts),
        count_stop_shorts: detected(&count_stop_shorts),
        count_stops: detected(&count_stops),
        encodes: detected(&encodes),
        encode_shorts: detected(&[sse2_encode_shorts(), encode_shorts(ssse3, avx2)].concat()),
        validates: detected(&validates),
        members: detected(&members),
    }
}

/// The short escapings of the SSE2 level, which every CPU runs: into a buffer, and into a new vector.
fn sse2_encode_shorts() -> Vec<(&'static str, bool, EncodeShort)> {
    let into: EncodeShort = |src, escapes, out| {
        spelled_small(
            src,
            escapes,
            out,
            |src, ascii, high| WithSse2.stops_small(src, ascii, high),
            |src, stops, _, spelling, out| {
                by_sixteens!(src.len(), |N| Some(WithSse2.escape_small::<N, { room_for(N) }>(
                    src,
                    stops,
                    spelling,
                    Room::of(out).slot()?
                )))
            },
        )
    };
    let all = Vec::from([("sse2_into", true, into)]);
    #[cfg(feature = "alloc")]
    let all = {
        let text: EncodeShort = |src, escapes, out| {
            let vector: EscapeToVec = |src, stops, _, spelling| WithSse2.escape_to_vec(src, stops, spelling);
            spelled_vector(src, escapes, out, |src, ascii, high| WithSse2.stops_small(src, ascii, high), vector)
        };
        [all, Vec::from([("sse2_text", true, text)])].concat()
    };
    all
}

/// The short escapings of the levels above SSE2, each with whether the CPU runs it, given that for SSSE3 and AVX2: into a buffer,
/// and into a new vector, which needs an allocator.
fn encode_shorts(ssse3: bool, avx2: bool) -> Vec<(&'static str, bool, EncodeShort)> {
    let all: Vec<(&str, bool, EncodeShort)> = Vec::from([
        (
            "ssse3_into",
            ssse3,
            (|src, escapes, out| {
                spelled_small(
                    src,
                    escapes,
                    out,
                    |src, ascii, high| WithSsse3.stops_small(src, ascii, high),
                    |src, stops, _, spelling, out| {
                        by_sixteens!(src.len(), |N| Some(WithSsse3.escape_small::<N, { room_for(N) }>(
                            src,
                            stops,
                            spelling,
                            Room::of(out).slot()?
                        )))
                    },
                )
            }) as EncodeShort,
        ),
        ("avx2_into", avx2, |src, escapes, out| {
            spelled_small(
                src,
                escapes,
                out,
                |src, ascii, high| WithAvx2.stops_small(src, ascii, high),
                |src, stops, _, spelling, out| {
                    by_sixteens!(src.len(), |N| Some(WithAvx2.escape_small::<N, { room_for(N) }>(
                        src,
                        stops,
                        spelling,
                        Room::of(out).slot()?
                    )))
                },
            )
        }),
    ]);
    #[cfg(feature = "alloc")]
    let all = [
        all,
        Vec::from([
            (
                "ssse3_text",
                ssse3,
                (|src, escapes, out| {
                    let vector: EscapeToVec = |src, stops, _, spelling| WithSsse3.escape_to_vec(src, stops, spelling);
                    spelled_vector(src, escapes, out, |src, ascii, high| WithSsse3.stops_small(src, ascii, high), vector)
                }) as EncodeShort,
            ),
            ("avx2_text", avx2, |src, escapes, out| {
                let vector: EscapeToVec = |src, stops, _, spelling| WithAvx2.escape_to_vec(src, stops, spelling);
                spelled_vector(src, escapes, out, |src, ascii, high| WithAvx2.stops_small(src, ascii, high), vector)
            }),
        ]),
    ]
    .concat();
    with_avx512! {
        let all = [
            all,
            Vec::from([("avx512_into", avx512(), (|src, escapes, out| {
                spelled_small(
                    src,
                    escapes,
                    out,
                    |src, ascii, high| feature_call!(stops_small_avx512(src, ascii, high)),
                    |src, stops, _, spelling, out| Some(feature_call!(escape_small_avx512::<{ room_for(4) }>(src, stops, spelling, Room::of(out).slot()?))),
                )
            }) as EncodeShort)]),
        ]
        .concat();
    }
    all
}

/// The whole answer under test, which holds that of every mode.
#[cfg(feature = "alloc")]
type Answer<'a> = Result<Cow<'a, [u8]>, Error>;

/// The input of `finish` decoded in mode `M` with SSSE3, whatever its length.
///
/// # Safety
///
/// The CPU runs SSSE3.
#[expect(unsafe_code, reason = "a level that the CPU may lack")]
unsafe fn decode_with_ssse3<M: Mode, F: Stored>(finish: F) -> F::Answer {
    if finish.src().len() < SMALL {
        WithSsse3.decode_small::<M, F>(finish)
    } else {
        WithSsse3.decode_long::<M, F>(finish, 0)
    }
}

/// The input of `finish` decoded in mode `M` with AVX2, whatever its length.
///
/// # Safety
///
/// The CPU runs AVX2 and POPCNT.
#[expect(unsafe_code, reason = "a level that the CPU may lack")]
unsafe fn decode_with_avx2<M: Mode, F: Stored>(finish: F) -> F::Answer {
    if finish.src().len() < SMALL {
        WithAvx2.decode_small::<M, F>(finish)
    } else {
        WithAvx2.decode_long::<M, F>(finish, 0)
    }
}

/// The input of `finish` decoded in mode `M` at the SSE2 level, whatever its length.
fn decode_with_sse2<M: Mode, F: Stored>(finish: F) -> F::Answer {
    if finish.src().len() < SMALL {
        WithSse2.decode_small::<M, F>(finish)
    } else {
        WithSse2.decode_long::<M, F>(finish, 0)
    }
}

/// The decoders of every level the CPU runs in mode `M`, for the tests and fuzz targets that compare backends: into a
/// caller's slice, and into a whole answer, which needs an allocator.
pub(crate) fn decodes<M: Mode>() -> Vec<(&'static str, Decode)> {
    let ssse3 = std::is_x86_feature_detected!("ssse3");
    let avx2 = std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("popcnt");
    let decodes: Vec<(&str, bool, Decode)> = Vec::from([
        (
            "sse2_into",
            true,
            (|src, out| into_slices::<M>(src, |slice| decode_with_sse2::<M, _>(Slice::<true>::new(src, Room::of(slice))), out)) as Decode,
        ),
        ("ssse3_into", ssse3, |src, out| {
            into_slices::<M>(
                src,
                |slice| feature_call!(decode_with_ssse3::<M, _>(Slice::<true>::new(src, Room::of(slice)))),
                out,
            )
        }),
        ("avx2_into", avx2, |src, out| {
            into_slices::<M>(
                src,
                |slice| feature_call!(decode_with_avx2::<M, _>(Slice::<true>::new(src, Room::of(slice)))),
                out,
            )
        }),
    ]);
    #[cfg(feature = "alloc")]
    let decodes = [
        decodes,
        Vec::from([
            (
                "sse2_whole",
                true,
                (|src, out| whole(decode_with_sse2::<M, Whole<'_, Answer<'_>>>(Whole::new(src)), out)) as Decode,
            ),
            ("ssse3_whole", ssse3, |src, out| {
                whole(feature_call!(decode_with_ssse3::<M, Whole<'_, Answer<'_>>>(Whole::new(src))), out)
            }),
            ("avx2_whole", avx2, |src, out| {
                whole(feature_call!(decode_with_avx2::<M, Whole<'_, Answer<'_>>>(Whole::new(src))), out)
            }),
        ]),
    ]
    .concat();
    with_avx512! {
        let decodes = [
            decodes,
            Vec::from([("avx512", avx512(), (|src, out| {
                into_slices::<M>(src, |slice| feature_call!(decode_avx512::<M>(src, &mut Room::of(slice))), out)
            }) as Decode)]),
        ]
        .concat();
    }
    detected(&decodes)
}

/// The entries of `all` whose flag says the CPU has their instruction set.
fn detected<F: Copy>(all: &[(&'static str, bool, F)]) -> Vec<(&'static str, F)> {
    all.iter().filter(|&&(_, has, _)| has).map(|&(name, _, entry)| (name, entry)).collect()
}
