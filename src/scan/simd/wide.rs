//! What the loops over long input take a step: thirty-two bytes, in one vector or in two of sixteen, so that a loop is
//! written once and its masks are 32 bits at every width.
#![expect(
    clippy::inline_always,
    reason = "vector methods must inline into the functions compiled with each vector feature"
)]

use crate::{
    HexCase,
    scan::{
        AsciiBits,
        HighBytes,
        simd::{
            encoder::hex_digits,
            stops::kept,
            vector::{Compact, Expand},
        },
    },
};

/// The bytes of a step.
pub(super) const STEP: usize = 32;

/// Thirty-two bytes whose comparisons give `0x00` or `0xFF` lanes. As for a [`Vector`], a value is the proof that the
/// CPU runs the instructions of its methods.
pub(crate) trait Wide: Copy {
    /// The tables of a class.
    type Class: Copy;
    /// The sixteen hex digits.
    type Digits: Copy;
    /// A half of it.
    type Half: Expand;
    /// What tells whether a decoder has met a `%` that starts no escape.
    type Faults: Copy;
    /// What tells that it has met none.
    fn no_faults(self) -> Self::Faults;

    /// The tables of the class that passes the ASCII bytes `ascii`.
    fn class(self, ascii: AsciiBits) -> Self::Class;
    /// The hex digits in `case`.
    fn hex_digits(self, case: HexCase) -> Self::Digits;
    /// The vector of `bytes`.
    fn load(self, bytes: &[u8; STEP]) -> Self;
    /// The vector of the 32 bytes from `from` on.
    ///
    /// # Safety
    ///
    /// The 32 bytes from `from` on are readable.
    #[expect(unsafe_code, reason = "the callers vouch for the bytes behind the pointer")]
    unsafe fn load_at(self, from: *const u8) -> Self;
    /// `byte` in every lane.
    fn splat(self, byte: u8) -> Self;
    /// `0xFF` where the lanes are equal.
    fn eq(self, other: Self) -> Self;
    /// Lane-wise OR.
    fn or(self, other: Self) -> Self;
    /// Lane-wise AND.
    fn and(self, other: Self) -> Self;
    /// Lane-wise XOR.
    fn xor(self, other: Self) -> Self;
    /// `0xFF` where the class of the tables `class` and the treatment `high` of non-ASCII bytes passes the lane.
    fn kept(self, class: Self::Class, high: HighBytes) -> Self;
    /// Bit `i` set where lane `i` is `0xFF`.
    fn mask(self) -> u32;
    /// Whether every lane is `0xFF`.
    fn all(self) -> bool;
    /// Whether some lane is `0xFF`.
    fn any(self) -> bool;

    /// Writes the lanes to the 32 bytes from `out` on.
    ///
    /// # Safety
    ///
    /// The 32 bytes from `out` on are writable.
    #[expect(unsafe_code, reason = "the callers vouch for the bytes behind the pointer")]
    unsafe fn store(self, out: *mut u8);

    /// Writes the lanes to `out` in order, those that `kept` marks as they are and the others as `%` and two of
    /// `digits`, and returns how many bytes that gives. It stores no byte past the 32nd from where the output of the
    /// last eight lanes starts.
    ///
    /// # Safety
    ///
    /// The bytes from `out` on that the lanes before the last eight give, and 32 more, are writable.
    #[expect(unsafe_code, reason = "the callers vouch for the bytes behind the pointer")]
    unsafe fn spell(self, digits: Self::Digits, kept: u32, out: *mut u8) -> usize;

    /// [`spell`](Wide::spell) for a caller that also has the lanes that `kept` marks as `0xFF` in `lanes`.
    ///
    /// # Safety
    ///
    /// As for [`spell`](Wide::spell).
    #[expect(unsafe_code, reason = "the callers vouch for the bytes behind the pointer")]
    unsafe fn spell_kept(self, lanes: Self, digits: Self::Digits, kept: u32, out: *mut u8) -> usize;

    /// Whether [`spell_alone`](Wide::spell_alone) and [`decode_alone`](Wide::decode_alone) take fewer steps than the
    /// ways that serve any bytes.
    const ALONE: bool;

    /// [`spell`](Wide::spell) of lanes of which none stays.
    ///
    /// # Safety
    ///
    /// The 96 bytes from `out` on are writable.
    #[expect(unsafe_code, reason = "the callers vouch for the bytes behind the pointer")]
    unsafe fn spell_alone(self, digits: Self::Digits, out: *mut u8);

    /// Decodes the `3 * octets` bytes from `from` on, for 16 or 8 `octets`, if they are escapes alone, and says whether
    /// they are. With `checks` a `%` that starts no escape makes them none. It writes to `out` in either case.
    ///
    /// # Safety
    ///
    /// The `3 * octets` bytes from `from` on are readable, and the `octets` bytes from `out` on writable.
    #[expect(unsafe_code, reason = "the callers vouch for the bytes behind the pointers")]
    unsafe fn decode_alone(self, from: *const u8, octets: usize, checks: bool, out: *mut u8) -> bool;

    /// The token of the halves.
    fn half(self) -> Self::Half;
    /// The vector of two halves.
    fn join(self, halves: [Self::Half; 2]) -> Self;

    /// [`spell`](Wide::spell) of the sixteen lanes of `half`, by the low sixteen bits of `kept`.
    ///
    /// # Safety
    ///
    /// As for [`spell`](Wide::spell).
    #[expect(unsafe_code, reason = "the callers vouch for the bytes behind the pointer")]
    unsafe fn spell_sixteen(self, half: Self::Half, digits: Self::Digits, kept: u64, out: *mut u8) -> usize;

    /// [`spell`](Wide::spell) of the first eight lanes of `half`.
    ///
    /// # Safety
    ///
    /// As for [`spell`](Wide::spell).
    #[expect(unsafe_code, reason = "the callers vouch for the bytes behind the pointer")]
    unsafe fn spell_eight(self, half: Self::Half, digits: Self::Digits, kept: u8, out: *mut u8) -> usize;

    /// The value of every lane as a hex digit, in its low four bits, and with `checks` in a form that tells the lanes
    /// that are none, which [`escapes`](Wide::escapes) and [`faults`](Wide::faults) read.
    fn digit(self, checks: bool) -> Self;
    /// The same lanes, as [`Vector::opaque`](crate::scan::simd::vector::Vector::opaque) gives them.
    fn opaque(self) -> Self;
    /// Those of the lanes `self`, which hold a `%`, that two digits follow, for the lanes one and two further on that
    /// [`digit`](Wide::digit) gave, as [`mask`](Wide::mask) and [`select`](Wide::select) read lanes.
    fn escapes(self, first: Self, second: Self) -> Self;
    /// `so_far` with the others of them, of which `found` is the mask.
    fn faults(self, found: u32, first: Self, second: Self, so_far: Self::Faults) -> Self::Faults;
    /// Whether [`faults`](Wide::faults) has met any.
    fn any_fault(self, faults: Self::Faults) -> bool;
    /// The lanes one further up, the last lane of `previous` first: what lies one byte before each lane.
    fn before(self, previous: Self) -> Self;
    /// The lanes two further on, and zero in the last two: what lies two bytes after each lane at the end of an input.
    fn at_end(self) -> Self;
    /// `high << 4 | low` in every lane, for the values that [`digit`](Wide::digit) gives digits.
    fn octet(high: Self, low: Self) -> Self;
    /// The lanes of `yes` where `lanes` is `0xFF`, and of `no` where it is `0x00`.
    fn select(lanes: Self, yes: Self, no: Self) -> Self;

    /// Writes the lanes that `dropped` does not mark to `out` in order, and returns how many. It writes no more than
    /// eight bytes past them, and none past the 32nd.
    ///
    /// # Safety
    ///
    /// The 32 bytes from `out` on are writable.
    #[expect(unsafe_code, reason = "the callers vouch for the bytes behind the pointer")]
    unsafe fn compact(self, dropped: u32, out: *mut u8) -> usize;
}

/// Two vectors of sixteen bytes, the first with the bytes that come first.
#[derive(Clone, Copy)]
pub(crate) struct Pair<V>(V, V);

impl<V: Copy> Pair<V> {
    /// The pair of `token` twice, the token the kernels start from.
    #[inline(always)]
    pub(crate) const fn new(token: V) -> Pair<V> {
        Pair(token, token)
    }
}

impl<V: Expand + Compact> Wide for Pair<V> {
    type Class = (V, V);
    type Digits = V;
    type Half = V;
    type Faults = V;

    #[inline(always)]
    fn no_faults(self) -> V {
        self.0.splat(0)
    }

    #[inline(always)]
    fn class(self, ascii: AsciiBits) -> (V, V) {
        self.0.tables(ascii)
    }

    #[inline(always)]
    fn hex_digits(self, case: HexCase) -> V {
        self.0.load(hex_digits(case))
    }

    #[inline(always)]
    fn load(self, bytes: &[u8; STEP]) -> Pair<V> {
        match V::split(bytes).0 {
            [first, second] => Pair(self.0.load(first), self.0.load(second)),
            _ => self,
        }
    }

    #[expect(unsafe_code, reason = "a vector load reads through a pointer")]
    #[inline(always)]
    unsafe fn load_at(self, from: *const u8) -> Pair<V> {
        // SAFETY: the caller has 32 readable bytes from `from` on, of which these are the first sixteen.
        let first = unsafe { self.0.load_at(from) };
        // SAFETY: as above, the last sixteen.
        let second = unsafe { self.0.load_at(from.add(16)) };
        Pair(first, second)
    }

    #[inline(always)]
    fn splat(self, byte: u8) -> Pair<V> {
        Pair::new(self.0.splat(byte))
    }

    #[inline(always)]
    fn eq(self, other: Pair<V>) -> Pair<V> {
        Pair(self.0.eq(other.0), self.1.eq(other.1))
    }

    #[inline(always)]
    fn or(self, other: Pair<V>) -> Pair<V> {
        Pair(self.0.or(other.0), self.1.or(other.1))
    }

    #[inline(always)]
    fn and(self, other: Pair<V>) -> Pair<V> {
        Pair(self.0.and(other.0), self.1.and(other.1))
    }

    #[inline(always)]
    fn xor(self, other: Pair<V>) -> Pair<V> {
        Pair(self.0.xor(other.0), self.1.xor(other.1))
    }

    #[inline(always)]
    fn kept(self, (low, high): (V, V), non_ascii: HighBytes) -> Pair<V> {
        Pair(kept(self.0, low, high, non_ascii), kept(self.1, low, high, non_ascii))
    }

    #[inline(always)]
    fn mask(self) -> u32 {
        low_half(V::masks([self.0, self.1]))
    }

    #[inline(always)]
    fn all(self) -> bool {
        self.0.and(self.1).all()
    }

    #[inline(always)]
    fn any(self) -> bool {
        self.0.or(self.1).any()
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn store(self, out: *mut u8) {
        // SAFETY: the caller has 32 writable bytes from `out` on, of which these are the first sixteen.
        unsafe {
            self.0.store_at(out);
        }
        // SAFETY: the caller has 32 writable bytes from `out` on, of which these are the last sixteen.
        unsafe {
            self.1.store_at(out.add(16));
        }
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn spell(self, digits: V, kept: u32, out: *mut u8) -> usize {
        // SAFETY: the caller has room for 32 bytes from where the output of the last eight lanes starts, which is no
        // earlier than that of the last eight of this half.
        let len = unsafe { self.0.spell(digits, u64::from(kept & 0xFFFF), out) };
        // SAFETY: the output of the second half follows, and the caller's promise is the same for it.
        let more = unsafe { self.1.spell(digits, u64::from(kept >> 16), out.add(len)) };
        len + more
    }

    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    #[inline(always)]
    unsafe fn spell_kept(self, lanes: Pair<V>, digits: V, kept: u32, out: *mut u8) -> usize {
        // SAFETY: as for `spell`.
        let len = unsafe { self.0.spell_kept(lanes.0, digits, u64::from(kept & 0xFFFF), out) };
        // SAFETY: as for `spell`.
        let more = unsafe { self.1.spell_kept(lanes.1, digits, u64::from(kept >> 16), out.add(len)) };
        len + more
    }

    const ALONE: bool = V::ALONE;

    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    #[inline(always)]
    unsafe fn spell_alone(self, digits: V, out: *mut u8) {
        // SAFETY: the caller has 96 writable bytes from `out` on, of which these are the first half.
        unsafe {
            self.0.spell_alone(digits, out);
        }
        // SAFETY: as above, the second half.
        unsafe {
            self.1.spell_alone(digits, out.add(48));
        }
    }

    #[expect(unsafe_code, reason = "a kernel that reads and writes through pointers")]
    #[inline(always)]
    unsafe fn decode_alone(self, from: *const u8, octets: usize, checks: bool, out: *mut u8) -> bool {
        // SAFETY: the caller's promise is the same.
        unsafe { self.0.decode_alone(from, octets, checks, out) }
    }

    #[inline(always)]
    fn half(self) -> V {
        self.0
    }

    #[inline(always)]
    fn join(self, [first, second]: [V; 2]) -> Pair<V> {
        Pair(first, second)
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn spell_sixteen(self, half: V, digits: V, kept: u64, out: *mut u8) -> usize {
        // SAFETY: the caller's promise is the same.
        unsafe { half.spell(digits, kept, out) }
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn spell_eight(self, half: V, digits: V, kept: u8, out: *mut u8) -> usize {
        // SAFETY: the caller's promise is the same.
        unsafe { half.spell_eight(digits, kept, out) }
    }

    #[inline(always)]
    fn digit(self, checks: bool) -> Pair<V> {
        Pair(self.0.digit(checks), self.1.digit(checks))
    }

    #[inline(always)]
    fn opaque(self) -> Pair<V> {
        Pair(self.0.opaque(), self.1.opaque())
    }

    #[inline(always)]
    fn escapes(self, first: Pair<V>, second: Pair<V>) -> Pair<V> {
        Pair(self.0.and(V::both_digits(first.0, second.0)), self.1.and(V::both_digits(first.1, second.1)))
    }

    #[inline(always)]
    fn faults(self, _found: u32, first: Pair<V>, second: Pair<V>, so_far: V) -> V {
        self.0.faults(first.0, second.0, self.1.faults(first.1, second.1, so_far))
    }

    #[inline(always)]
    fn any_fault(self, faults: V) -> bool {
        faults.any_fault()
    }

    #[inline(always)]
    fn before(self, previous: Pair<V>) -> Pair<V> {
        Pair(self.0.before(previous.1), self.1.before(self.0))
    }

    #[inline(always)]
    fn at_end(self) -> Pair<V> {
        Pair(self.0.two_on(self.1), self.1.two_on(self.1.splat(0)))
    }

    #[inline(always)]
    fn octet(high: Pair<V>, low: Pair<V>) -> Pair<V> {
        Pair(V::pack(high.0, low.0), V::pack(high.1, low.1))
    }

    #[inline(always)]
    fn select(lanes: Pair<V>, yes: Pair<V>, no: Pair<V>) -> Pair<V> {
        Pair(V::select(lanes.0, yes.0, no.0), V::select(lanes.1, yes.1, no.1))
    }

    #[inline(always)]
    #[expect(unsafe_code, reason = "a kernel that writes through a pointer")]
    unsafe fn compact(self, dropped: u32, out: *mut u8) -> usize {
        let [first, second, third, fourth] = dropped.to_le_bytes();
        // SAFETY: the caller has 32 writable bytes from `out` on, and this writes within the first sixteen.
        let len = unsafe { self.0.compact([first, second], out) };
        // SAFETY: the first half gave at most sixteen bytes, so sixteen more are writable from the end of its output
        // on.
        let more = unsafe { self.1.compact([third, fourth], out.add(len)) };
        len + more
    }
}

/// The low 32 bits of `mask`, a mask of 32 lanes.
#[inline(always)]
pub(super) const fn low_half(mask: u64) -> u32 {
    let [first, second, third, fourth, ..] = mask.to_le_bytes();
    u32::from_le_bytes([first, second, third, fourth])
}
