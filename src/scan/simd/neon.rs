//! The AArch64 NEON backend. NEON is part of the AArch64 baseline, so it is chosen at compile time with no detection.
//!
//! This module compiles only where the target enables NEON, as the `cfg_if!` of `scan` requires, so its entry points run
//! the kernels themselves, with no function compiled for the feature in between.
#![expect(clippy::inline_always, reason = "vector methods must inline into the functions compiled with NEON")]

#[cfg(feature = "alloc")]
pub(crate) use crate::scan::simd::split::{Splitter, take_sequence};
use crate::scan::{
    AsciiBits,
    Escapes,
    HighBytes,
    Room,
    ScanClass,
    Slot,
    Spelling,
    mode::Mode,
    simd::{
        decoder::{self, Stored},
        encoder,
        stops,
        tables::{EIGHTS, compaction_of, eight_len, kept_of},
        validator,
        vector::{BIT, Compact, DecodeLanes, Expand, Lookup, Vector, Words},
        wide::Pair,
    },
};
#[cfg(feature = "alloc")]
use crate::scan::{DecodeWhole, simd::split};
#[cfg(any(test, pct_fuzzing))]
use crate::scan::{
    backends::{CountStops, Decode, Encode, EncodeShort, FindStop, Members, Validate, Variants, fits, short_check, spelled_small},
    room_for,
};
#[cfg(any(feature = "alloc", test))]
use alloc::vec::Vec;
use core::arch::{
    aarch64::{
        uint8x8x3_t,
        uint8x16_t,
        uint8x16x2_t,
        uint8x16x3_t,
        uint8x16x4_t,
        vaddlvq_u8,
        vandq_u8,
        vbicq_u8,
        vbslq_u8,
        vceqq_u8,
        vcltq_u8,
        vcltzq_s8,
        vcombine_u8,
        vcreate_u8,
        vdupq_n_u8,
        veorq_u8,
        vextq_u8,
        vgetq_lane_u16,
        vgetq_lane_u32,
        vgetq_lane_u64,
        vld1q_u8,
        vld3_u8,
        vld3q_u8,
        vmaxvq_u8,
        vminvq_u8,
        vmlaq_u8,
        vorrq_u8,
        vpaddd_u64,
        vpaddq_u8,
        vqtbl1q_u8,
        vqtbl2q_u8,
        vqtbl4q_u8,
        vreinterpretq_s8_u8,
        vreinterpretq_u8_u64,
        vreinterpretq_u16_u8,
        vreinterpretq_u32_u8,
        vreinterpretq_u64_u8,
        vshrq_n_u8,
        vsliq_n_u8,
        vst1q_u8,
        vst3q_u8,
        vsubq_u8,
        vtstq_u8,
        vzip1q_u64,
        vzip2q_u64,
    },
    asm,
};

/// Sixteen bytes in a NEON register.
#[derive(Clone, Copy)]
pub(crate) struct Neon(uint8x16_t);

impl Neon {
    /// A vector of zeros, the token the kernels start from. The target enables NEON.
    #[inline(always)]
    fn new() -> Neon {
        Neon(feature_call!(vdupq_n_u8(0)))
    }
}

impl Vector for Neon {
    const LANES: usize = 16;
    const FULL: u64 = 0xFFFF;
    type Chunk = [u8; 16];

    #[inline(always)]
    fn split(bytes: &[u8]) -> (&[[u8; 16]], &[u8]) {
        bytes.as_chunks()
    }

    #[inline(always)]
    fn last(bytes: &[u8]) -> Option<&[u8; 16]> {
        bytes.last_chunk()
    }

    #[inline(always)]
    fn load(self, chunk: &[u8; 16]) -> Neon {
        #[expect(unsafe_code, reason = "a vector load reads through a pointer")]
        // SAFETY: a `Neon` value exists only where the CPU has NEON, the chunk is sixteen readable bytes, and `vld1q_u8`
        // needs no alignment.
        let vector = unsafe { vld1q_u8(chunk.as_ptr()) };
        Neon(vector)
    }

    #[inline(always)]
    fn splat(self, byte: u8) -> Neon {
        Neon(vector_op!(vdupq_n_u8(byte)))
    }

    #[inline(always)]
    fn eq(self, other: Neon) -> Neon {
        Neon(vector_op!(vceqq_u8(self.0, other.0)))
    }

    #[inline(always)]
    fn or(self, other: Neon) -> Neon {
        Neon(vector_op!(vorrq_u8(self.0, other.0)))
    }

    #[inline(always)]
    fn and(self, other: Neon) -> Neon {
        Neon(vector_op!(vandq_u8(self.0, other.0)))
    }

    #[inline(always)]
    fn hex(self) -> Neon {
        Neon(vector_op!({
            let digit = vcltq_u8(vsubq_u8(self.0, vdupq_n_u8(b'0')), vdupq_n_u8(10));
            let letter = vcltq_u8(vsubq_u8(vorrq_u8(self.0, vdupq_n_u8(0x20)), vdupq_n_u8(b'a')), vdupq_n_u8(6));
            vorrq_u8(digit, letter)
        }))
    }

    #[inline(always)]
    fn opaque(self) -> Neon {
        let lanes: uint8x16_t;
        #[expect(unsafe_code, reason = "an empty `asm!` whose result the compiler knows nothing of")]
        // SAFETY: it has no instruction, and gives the register back as it got it.
        unsafe {
            asm!("/* {0:v} */", inlateout(vreg) self.0 => lanes, options(pure, nomem, nostack, preserves_flags));
        }
        Neon(lanes)
    }

    #[inline(always)]
    fn mask(self) -> u64 {
        // One distinct bit per lane, then three pairwise additions: the first two bytes hold lanes 0-7 and 8-15.
        u64::from(vector_op!({
            let bits = vcreate_u8(0x8040_2010_0804_0201);
            let lanes = vandq_u8(self.0, vcombine_u8(bits, bits));
            let pairs = vpaddq_u8(lanes, lanes);
            let quads = vpaddq_u8(pairs, pairs);
            vgetq_lane_u16::<0>(vreinterpretq_u16_u8(vpaddq_u8(quads, quads)))
        }))
    }

    #[inline(always)]
    fn all(self) -> bool {
        vector_op!(vminvq_u8(self.0)) == 0xFF
    }

    #[inline(always)]
    fn any(self) -> bool {
        // The sum of the halves, which is zero for no two that hold `0xFF` and `0x00` alone and are not both zero: the
        // lowest byte of one that is `0xFF` takes a `0x01` to come to zero.
        vector_op!(vpaddd_u64(vreinterpretq_u64_u8(self.0))) != 0
    }

    #[inline(always)]
    fn masks<const N: usize>(lanes: [Neon; N]) -> u64 {
        // One distinct bit per lane, then pairwise additions across the vectors: the third round leaves one byte for
        // every eight lanes, so up to 64 lanes take one mask to a general register, where a mask each would take four.
        vector_op!({
            let bits = vcreate_u8(0x8040_2010_0804_0201);
            let bits = vcombine_u8(bits, bits);
            let mut weighed = lanes;
            for lanes in &mut weighed {
                *lanes = Neon(vandq_u8(lanes.0, bits));
            }
            match *weighed.as_slice() {
                [Neon(a), Neon(b)] => {
                    let pairs = vpaddq_u8(a, b);
                    let quads = vpaddq_u8(pairs, pairs);
                    u64::from(vgetq_lane_u32::<0>(vreinterpretq_u32_u8(vpaddq_u8(quads, quads))))
                }
                [Neon(a), Neon(b), Neon(c)] => {
                    let quads = vpaddq_u8(vpaddq_u8(a, b), vpaddq_u8(c, c));
                    vgetq_lane_u64::<0>(vreinterpretq_u64_u8(vpaddq_u8(quads, quads))) & 0xFFFF_FFFF_FFFF
                }
                [Neon(a), Neon(b), Neon(c), Neon(d)] => {
                    let quads = vpaddq_u8(vpaddq_u8(a, b), vpaddq_u8(c, d));
                    vgetq_lane_u64::<0>(vreinterpretq_u64_u8(vpaddq_u8(quads, quads)))
                }
                _ => lanes.iter().enumerate().fold(0, |mask, (n, lanes)| mask | lanes.mask() << (16 * n)),
            }
        })
    }
}

impl Lookup for Neon {
    #[inline(always)]
    fn tables(self, ascii: AsciiBits) -> (Neon, Neon) {
        let [low, high] = ascii.words();
        (self.words(low, high), self.load(&BIT))
    }

    #[inline(always)]
    fn keep(self, bitmap: Neon, bit: Neon) -> Neon {
        Neon(vector_op!({
            let bytes = vqtbl1q_u8(bitmap.0, vshrq_n_u8::<3>(self.0));
            let bits = vqtbl1q_u8(bit.0, vandq_u8(self.0, vdupq_n_u8(0x07)));
            vtstq_u8(bytes, bits)
        }))
    }

    #[inline(always)]
    fn high(self) -> Neon {
        Neon(vector_op!(vcltzq_s8(vreinterpretq_s8_u8(self.0))))
    }

    #[inline(always)]
    fn less(self, other: Neon) -> Neon {
        Neon(vector_op!(vsubq_u8(self.0, other.0)))
    }

    #[inline(always)]
    fn total(self) -> usize {
        usize::from(vector_op!(vaddlvq_u8(self.0)))
    }
}

impl Words for Neon {
    #[inline(always)]
    fn words(self, low: u64, high: u64) -> Neon {
        Neon(vector_op!(vcombine_u8(vcreate_u8(low), vcreate_u8(high))))
    }
}

impl Expand for Neon {
    #[inline(always)]
    fn xor(self, other: Neon) -> Neon {
        Neon(vector_op!(veorq_u8(self.0, other.0)))
    }

    #[inline(always)]
    fn digits(self, table: Neon) -> (Neon, Neon) {
        vector_op!((
            Neon(vqtbl1q_u8(table.0, vshrq_n_u8::<4>(self.0))),
            Neon(vqtbl1q_u8(table.0, vandq_u8(self.0, vdupq_n_u8(0x0F))))
        ))
    }

    #[inline(always)]
    fn halves(self, other: Neon) -> (Neon, Neon) {
        vector_op!({
            let (a, b) = (vreinterpretq_u64_u8(self.0), vreinterpretq_u64_u8(other.0));
            (Neon(vreinterpretq_u8_u64(vzip1q_u64(a, b))), Neon(vreinterpretq_u8_u64(vzip2q_u64(a, b))))
        })
    }

    #[inline(always)]
    fn pick(self, index: Neon) -> Neon {
        Neon(vector_op!(vqtbl1q_u8(self.0, index.0)))
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn store_at(self, out: *mut u8) {
        // SAFETY: a `Neon` value exists only where the CPU has NEON, the caller has sixteen writable bytes from `out`
        // on, and `vst1q_u8` needs no alignment.
        unsafe {
            vst1q_u8(out, self.0);
        }
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn spell(self, digits: Neon, kept: u64, out: *mut u8) -> usize {
        let (high, low) = self.digits(digits);
        let (copied_front, copied_back) = self.halves(high);
        let (escape_front, escape_back) = low.halves(self.splat(b'%'));
        let [front, back, ..] = kept.to_le_bytes();
        // SAFETY: the caller has room for 32 bytes from where the output of the last eight lanes starts, which is no
        // earlier than here.
        let len = unsafe { spell_eight(copied_front, escape_front, front, out) };
        // SAFETY: the output of the last eight lanes starts here, and the caller has room for 32 bytes.
        let more = unsafe { spell_eight(copied_back, escape_back, back, out.add(len)) };
        len + more
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn spell_eight(self, digits: Neon, kept: u8, out: *mut u8) -> usize {
        let (high, low) = self.digits(digits);
        let (copied, _) = self.halves(high);
        let (escape, _) = low.halves(self.splat(b'%'));
        // SAFETY: the caller's promise is the same.
        unsafe { spell_eight(copied, escape, kept, out) }
    }
}

/// Writes the output of eight bytes to `out` and returns its length: the entry of [`EIGHTS`] for `kept`, the bytes that
/// stay, picks it from `copied`, the bytes as copied and their high digits, and `escape`, their low digits and `%`.
/// Both vectors are stored whatever the length.
///
/// # Safety
///
/// The 32 bytes from `out` on are writable.
#[inline(always)]
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
unsafe fn spell_eight(copied: Neon, escape: Neon, kept: u8, out: *mut u8) -> usize {
    #[expect(clippy::indexing_slicing, reason = "a byte indexes one of the 256 entries")]
    let entry = &EIGHTS.0[usize::from(kept)];
    let [front, back] = entry;
    let (front, back) = (copied.load(front), copied.load(back));
    let source = uint8x16x2_t(copied.0, escape.0);
    let (front, back) = vector_op!((Neon(vqtbl2q_u8(source, front.0)), Neon(vqtbl2q_u8(source, back.0))));
    // SAFETY: the caller has 32 writable bytes from `out` on.
    unsafe {
        front.store_at(out);
    }
    // SAFETY: the caller has 32 writable bytes from `out` on.
    unsafe {
        back.store_at(out.add(16));
    }
    eight_len(entry)
}

impl DecodeLanes for Neon {
    type Narrow = Neon;

    #[inline(always)]
    fn narrow(self) -> Neon {
        self
    }

    #[inline(always)]
    fn join(self, [narrow, _]: [Neon; 2]) -> Neon {
        narrow
    }

    #[inline(always)]
    fn sixteen(self, _k: usize) -> Neon {
        self
    }

    #[inline(always)]
    fn hex_value(self) -> Neon {
        // The low four bits of `0` to `9` are their value, and those of a letter, which alone has bit 6, nine less.
        Neon(vector_op!(vmlaq_u8(self.0, vshrq_n_u8::<6>(self.0), vdupq_n_u8(9))))
    }

    #[inline(always)]
    fn one_on(self, next: Neon) -> Neon {
        Neon(vector_op!(vextq_u8::<1>(self.0, next.0)))
    }

    #[inline(always)]
    fn two_on(self, next: Neon) -> Neon {
        Neon(vector_op!(vextq_u8::<2>(self.0, next.0)))
    }

    #[inline(always)]
    fn pack(high: Neon, low: Neon) -> Neon {
        Neon(vector_op!(vsliq_n_u8::<4>(low.0, high.0)))
    }

    #[inline(always)]
    fn select(mask: Neon, yes: Neon, no: Neon) -> Neon {
        Neon(vector_op!(vbslq_u8(mask.0, yes.0, no.0)))
    }
}

/// The value of every byte from `0` on that is a hex digit, with bit 4 set, and zero for the others.
const HEX_DIGITS: &[[u8; 16]; 4] = &{
    let mut table = [[0; 16]; 4];
    let mut rest = table.as_flattened_mut();
    let mut byte = b'0';
    while let [entry, tail @ ..] = rest {
        *entry = match byte {
            b'0'..=b'9' => 0x10 | (byte - b'0'),
            b'A'..=b'F' => 0x10 | (byte - b'A' + 10),
            b'a'..=b'f' => 0x10 | (byte - b'a' + 10),
            _ => 0,
        };
        byte += 1;
        rest = tail;
    }
    table
};

impl Compact for Neon {
    const ALONE: bool = true;

    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    #[inline(always)]
    unsafe fn spell_alone(self, digits: Neon, out: *mut u8) {
        let (high, low) = self.digits(digits);
        let escapes = uint8x16x3_t(self.splat(b'%').0, high.0, low.0);
        // SAFETY: a `Neon` value exists only where the CPU has NEON, the caller has 48 writable bytes from `out` on,
        // and `vst3q_u8` needs no alignment.
        unsafe {
            vst3q_u8(out, escapes);
        }
    }

    #[expect(unsafe_code, reason = "a kernel that reads and writes through pointers")]
    #[inline(always)]
    unsafe fn decode_alone(self, from: *const u8, octets: usize, checks: bool, out: *mut u8) -> bool {
        let (percents, high, low) = if octets == 16 {
            // SAFETY: a `Neon` value exists only where the CPU has NEON, the caller has 48 readable bytes from `from`
            // on, and `vld3q_u8` needs no alignment.
            let uint8x16x3_t(percents, high, low) = unsafe { vld3q_u8(from) };
            (percents, high, low)
        } else {
            // SAFETY: as above, for 24 bytes.
            let uint8x8x3_t(percents, high, low) = unsafe { vld3_u8(from) };
            vector_op!((vcombine_u8(percents, percents), vcombine_u8(high, high), vcombine_u8(low, low)))
        };
        let (high, low) = (Neon(high).digit(checks), Neon(low).digit(checks));
        let mut escapes = Neon(percents).eq(self.splat(b'%')).opaque();
        if checks {
            escapes = escapes.and(Neon::both_digits(high, low).opaque());
        }
        let decoded = Neon::pack(high, low);
        if octets == 16 {
            // SAFETY: the caller has sixteen writable bytes from `out` on.
            unsafe {
                decoded.store_at(out);
            }
        } else {
            let half = vector_op!(vgetq_lane_u64::<0>(vreinterpretq_u64_u8(decoded.0)));
            // SAFETY: the caller has eight writable bytes from `out` on.
            unsafe {
                out.cast::<u64>().write_unaligned(half);
            }
        }
        escapes.all()
    }

    #[inline(always)]
    fn compaction(self, dropped: [u8; 2]) -> Neon {
        let [front, back] = compaction_of(dropped);
        self.words(front, back)
    }

    #[inline(always)]
    fn digit(self, checks: bool) -> Neon {
        if !checks {
            return self.hex_value();
        }
        // The digits lie within 55 values from `0` on, so a table of 64 entries gives each its value, and zero for any
        // other byte. Bit 4 marks a digit, and goes when the values of two are put together.
        let [a, b, c, d] = HEX_DIGITS;
        let table = uint8x16x4_t(self.load(a).0, self.load(b).0, self.load(c).0, self.load(d).0);
        Neon(vector_op!(vqtbl4q_u8(table, vsubq_u8(self.0, vdupq_n_u8(b'0')))))
    }

    #[inline(always)]
    fn both_digits(first: Neon, second: Neon) -> Neon {
        Neon(vector_op!(vtstq_u8(first.0, second.0)))
    }

    #[inline(always)]
    fn faults(self, first: Neon, second: Neon, so_far: Neon) -> Neon {
        // Bit 4 is set in the values of digits alone, so it stays in the lanes that lack one.
        so_far.or(Neon(vector_op!(vbicq_u8(self.0, vandq_u8(first.0, second.0)))))
    }

    #[inline(always)]
    fn any_fault(self) -> bool {
        vector_op!(vmaxvq_u8(self.and(self.splat(0x10)).0)) != 0
    }

    #[expect(unsafe_code, reason = "a vector load reads through a pointer")]
    #[inline(always)]
    unsafe fn load_at(self, from: *const u8) -> Neon {
        // SAFETY: a `Neon` value exists only where the CPU has NEON, the caller has sixteen readable bytes from `from`
        // on, and `vld1q_u8` needs no alignment.
        Neon(unsafe { vld1q_u8(from) })
    }

    #[inline(always)]
    fn before(self, previous: Neon) -> Neon {
        Neon(vector_op!(vextq_u8::<15>(previous.0, self.0)))
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn compact(self, dropped: [u8; 2], out: *mut u8) -> usize {
        let lanes = vector_op!(vreinterpretq_u64_u8(self.pick(self.compaction(dropped)).0));
        let [len, more] = dropped.map(kept_of);
        let (front, back) = vector_op!((vgetq_lane_u64::<0>(lanes), vgetq_lane_u64::<1>(lanes)));
        // SAFETY: the caller has sixteen writable bytes from `out` on, of which this writes the first eight.
        unsafe {
            out.cast::<u64>().write_unaligned(front);
        }
        // SAFETY: as above, and the first half gave at most eight bytes, so eight more are writable from its end on.
        unsafe {
            out.add(len).cast::<u64>().write_unaligned(back);
        }
        len + more
    }
}

/// The position of the first byte of `hay` that `class` does not pass, or the length of `hay`.
pub(crate) fn find_stop(hay: &[u8], class: &ScanClass) -> usize {
    stops::find_stop(Neon::new(), hay, class.ascii(), class.high())
}

/// The position of the first byte of `hay`, shorter than 32 bytes, that `class` does not pass, or the length of `hay`.
#[inline]
pub(crate) fn find_stop_short(hay: &[u8], class: &ScanClass) -> usize {
    stops::find_stop_short(Neon::new(), hay, class.ascii(), class.high())
}

/// [`find_stop_short`] for a class that no caller has as a constant.
#[inline]
pub(crate) fn find_stop_any(hay: &[u8], class: &ScanClass) -> usize {
    find_stop_short(hay, class)
}

/// The number of bytes of `hay` that `class` does not pass.
pub(crate) fn count_stops(hay: &[u8], class: &ScanClass) -> usize {
    stops::count_stops(Neon::new(), hay, class)
}

/// The number of bytes of `hay`, shorter than 32 bytes, that `class` does not pass.
#[inline]
pub(crate) fn count_stops_short(hay: &[u8], class: &ScanClass) -> usize {
    stops::count_stops_short(Neon::new(), hay, class.ascii(), class.high())
}

/// The bytes of `src`, shorter than 64 bytes, that the class of the ASCII bytes `ascii` and the treatment `high` of
/// non-ASCII bytes does not pass, as one bit each.
#[inline(always)]
pub(crate) fn stops_small(src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    if src.len() < 32 {
        stops_short(src, ascii, high)
    } else {
        stops_medium(src, ascii, high)
    }
}

/// [`stops_small`] of fewer than 32 bytes.
#[inline]
pub(crate) fn stops_short(src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    stops::stops_short(Neon::new(), src, ascii, high)
}

/// [`stops_small`] of 32 to 63 bytes, out of line, so that the short path stays small.
#[inline(never)]
fn stops_medium(src: &[u8], ascii: AsciiBits, high: HighBytes) -> u64 {
    stops::stops_medium(Neon::new(), src, ascii, high)
}

/// Escapes `src`, 32 bytes or more, into `room` as `escapes` says, and returns how many bytes it read and wrote. With
/// `fits` it asks at no step whether there is room.
///
/// # Safety
///
/// `fits` is false, or the output of `src` and [`SLACK`](crate::scan::room::SLACK) bytes more fit `room`.
#[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
pub(crate) unsafe fn encode(src: &[u8], escapes: &Escapes, room: &mut Room<'_>, fits: bool) -> (usize, usize) {
    // SAFETY: the caller's promise is the same.
    unsafe { encoder::encode(Pair::new(Neon::new()), src, escapes, room, fits) }
}

/// Escapes the bytes of `src`, which fills `N` sixteens, that `stops` marks, as `spelling` says, into `out`, and
/// returns the length of the output.
pub(crate) fn escape_small<const N: usize, const ROOM: usize>(src: &[u8], stops: u64, _ascii: AsciiBits, spelling: Spelling, out: Slot<'_, ROOM>) -> usize {
    encoder::escape_small::<_, N, ROOM>(Pair::new(Neon::new()), src, stops, spelling, out)
}

/// Escapes the bytes of `src`, shorter than 64 bytes, that `stops` marks, as `spelling` says, into a new vector.
#[cfg(feature = "alloc")]
#[inline(always)]
pub(crate) fn escape_to_vec(src: &[u8], stops: u64, _ascii: AsciiBits, spelling: Spelling) -> Vec<u8> {
    if src.len() <= 16 {
        escape_one(src, stops, spelling)
    } else {
        escape_more(src, stops, spelling)
    }
}

/// [`escape_to_vec`] of at most sixteen bytes, out of line, so that it saves its own registers alone.
#[cfg(feature = "alloc")]
#[inline(never)]
fn escape_one(src: &[u8], stops: u64, spelling: Spelling) -> Vec<u8> {
    encoder::escape_one(Pair::new(Neon::new()), src, stops, spelling)
}

/// [`escape_to_vec`] of 17 to 63 bytes, out of line for the same reason.
#[cfg(feature = "alloc")]
#[inline(never)]
fn escape_more(src: &[u8], stops: u64, spelling: Spelling) -> Vec<u8> {
    encoder::escape_more(Pair::new(Neon::new()), src, stops, spelling)
}

/// Whether the escapes of `bytes`, at most 32 of them, are known to be valid without the full check.
#[inline]
pub(crate) fn surely_valid(bytes: &[u8]) -> bool {
    validator::surely_valid(Neon::new(), bytes, false)
}

/// Checks that every `%` of `bytes`, at most 32 of them, starts an escape.
///
/// Out of line: inlined at both call sites of the validation, it doubled that function, and 8 bytes took 1.05 to 1.11
/// times as long on an Apple M3 Max (the measurement of 2026-12-20).
#[inline(never)]
pub(crate) fn validate_short(bytes: &[u8]) -> Result<(), usize> {
    validator::validate_short(Neon::new(), bytes)
}

/// Checks that every `%` of `bytes`, 33 to 63 of them, starts an escape.
pub(crate) fn validate_medium(bytes: &[u8]) -> Result<(), usize> {
    validator::validate_medium(Neon::new(), bytes)
}

/// Checks that every `%` of `bytes` starts an escape.
pub(crate) fn validate(bytes: &[u8]) -> Result<(), usize> {
    validator::validate(Neon::new(), bytes)
}

/// Whether every byte of `bytes` that `class` does not pass is known to belong to an escape.
#[inline(never)]
pub(crate) fn members(bytes: &[u8], class: &ScanClass) -> bool {
    validator::members(Neon::new(), Neon::new(), bytes, class)
}

/// Whether `bytes`, at most 32 of them, hold nothing that decoding in mode `M` stops at.
#[inline]
pub(crate) fn nothing_to_decode<M: Mode>(bytes: &[u8]) -> bool {
    decoder::nothing_to_decode::<_, M>(Neon::new(), bytes, !M::STRICT, false)
}

/// The marks of the first 64 bytes of the form `rest`, for its splitter. Out of line: one call serves every pair of
/// the window, and the kernel stays out of each loop over the pairs of a form.
#[cfg(feature = "alloc")]
#[inline(never)]
pub(crate) fn split_window(rest: &[u8]) -> Splitter {
    split::window(Neon::new(), rest)
}

/// Decodes `src`, shorter than 64 bytes, in mode `M`: by its function out of line, from which the kernel is a jump away.
#[cfg(feature = "alloc")]
#[inline(always)]
pub(crate) fn decode_here<M: DecodeWhole>(src: &[u8]) -> M::Answer<'_> {
    M::small(src)
}

/// Decodes the input of `finish`, shorter than 64 bytes, in mode `M`.
#[inline(always)]
pub(crate) fn decode_small<M: Mode, F: Stored>(finish: F) -> F::Answer {
    match finish.src().len() {
        0..=16 => decode_sixteens::<M, F, 1>(finish),
        17..=32 => decode_sixteens::<M, F, 2>(finish),
        _ => decode_sixteens::<M, F, 4>(finish),
    }
}

/// [`decode_small`] of input that fits `N` sixteens, out of line, so that each saves its own registers alone.
#[inline(never)]
fn decode_sixteens<M: Mode, F: Stored, const N: usize>(finish: F) -> F::Answer {
    decoder::decode_small::<_, M, F, N>(Neon::new(), finish)
}

/// Decodes the input of `finish`, 64 bytes or more, in which nothing changes before `first`, in mode `M`.
#[inline(never)]
pub(crate) fn decode_long<M: Mode, F: Stored>(finish: F, first: usize) -> F::Answer {
    decoder::decode_long::<_, M, F>(Pair::new(Neon::new()), finish, first)
}

/// Each entry point of the backend beside the dispatch, for the tests and fuzz targets that compare backends.
#[cfg(any(test, pct_fuzzing))]
pub(crate) fn variants() -> Variants {
    let small: EncodeShort = |src, escapes, out| {
        spelled_small(src, escapes, out, stops_small, |src, stops, ascii, spelling, out| {
            by_sixteens!(src.len(), |N| Some(escape_small::<N, { room_for(N) }>(
                src,
                stops,
                ascii,
                spelling,
                Room::of(out).slot()?
            )))
        })
    };
    let kernel: Encode = |src, escapes, room| {
        let fits = fits(src, escapes, room);
        #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
        // SAFETY: `fits` says that the output and the slack fit.
        unsafe {
            encode(src, escapes, room, fits)
        }
    };
    let validates: [(&str, Validate); 2] = [("neon_short", |bytes| short_check(validate_short, validate_medium, bytes)), ("neon", validate)];
    Variants {
        find_stops: Vec::from([("neon", find_stop as FindStop)]),
        find_stop_shorts: Vec::from([("neon", find_stop_short as FindStop)]),
        count_stop_shorts: Vec::from([("neon", count_stops_short as CountStops)]),
        count_stops: Vec::from([("neon", count_stops as CountStops)]),
        encodes: Vec::from([("neon", kernel)]),
        encode_shorts: Vec::from([("neon", small)]),
        validates: Vec::from(validates),
        members: Vec::from([("neon", members as Members)]),
    }
}

/// No decoder beside the dispatch, which has one level here.
#[cfg(any(test, pct_fuzzing))]
pub(crate) fn decodes<M: Mode>() -> Vec<(&'static str, Decode)> {
    Vec::new()
}
