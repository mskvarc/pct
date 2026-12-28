//! The lists of a form: the values of the pairs that share a name.

use crate::{form::Field, scan::split::Known};
use alloc::{borrow::Cow, vec::Vec};

/// How many lists search the pairs for their name before all pairs are chained by name.
///
/// A search compares one word for each pair. The chains take a sort of the pairs, which costs as much as some tens of
/// searches, so a struct with a few lists is better off without them. The bound is low because what has more lists than
/// a struct is a map of lists, whose every name is one: each search before the chains is then work that they do again.
pub(crate) const SEARCHES: usize = 8;

/// The pairs that come after the first list of a form. The form reads on from here, and a list takes the later pairs
/// of its name here, which the form then skips.
///
/// The form is split once: the first list moves the pairs that are left out of the iterator. A list searches them for
/// its name, and after [`SEARCHES`] lists each pair is chained to the next of its name, so a form with many names that
/// are all lists costs `n log n` and not `n` for each name.
pub(crate) struct Lists<'de> {
    /// The pairs, in the order written.
    later: Vec<Later<'de>>,
    /// The [`key`] of the name of each pair. They are apart from the pairs so that a search reads eight of them from
    /// one line of the cache, where it would read one pair.
    keys: Vec<u64>,
    /// The place of the pair that the form reads next.
    next: usize,
    /// How many lists have searched the pairs.
    searches: usize,
    /// Whether every pair that was not read before is chained to the next of its name.
    chained: bool,
}

/// A pair that comes after the first list of a form.
struct Later<'de> {
    /// The name.
    name: Field<'de>,
    /// The value.
    value: Field<'de>,
    /// Whether a list took the pair.
    taken: bool,
    /// The place of the next pair of this name, and no place after the last: among the pairs that the last search
    /// found, and among all of them once they are chained.
    following: usize,
}

/// The place that follows the last pair of a chain, which no pair has.
const END: usize = usize::MAX;

impl<'de> Lists<'de> {
    /// Collects `pairs`, the pairs that the form has not read when its first list is asked for.
    pub(crate) fn new(pairs: impl Iterator<Item = (Field<'de>, Field<'de>)>) -> Lists<'de> {
        let later: Vec<_> = pairs
            .map(|(name, value)| Later {
                name,
                value,
                taken: false,
                following: END,
            })
            .collect();
        let keys = later.iter().map(|later| later.name).map(|name| match name.known {
            Known::Nothing => key(name.octets(), name.octets().count()),
            Known::Octets | Known::Text => key_of(name.bytes),
        });
        Lists {
            keys: keys.collect(),
            later,
            next: 0,
            searches: 0,
            chained: false,
        }
    }

    /// The pair that the form reads next: the first that no list took.
    pub(crate) fn next_unread(&mut self) -> Option<(Field<'de>, Field<'de>)> {
        while let Some(later) = self.later.get(self.next) {
            self.next += 1;
            if !later.taken {
                return Some((later.name, later.value));
            }
        }
        None
    }

    /// Takes the pairs that the form has not read and that have the name of `name`, the name of the pair that the form
    /// has read last, and gives their values in the order written. The iterator knows how many they are, so the list is
    /// allocated once.
    pub(crate) fn take(&mut self, name: Field<'de>) -> Values<'_, 'de> {
        // The pair that asked for the first list is not among these, but a search precedes every chain.
        match self.next.checked_sub(1) {
            Some(last) if self.searches >= SEARCHES => self.follow(last),
            _ => {
                self.searches += 1;
                self.search(&name.decode_utf8_lossy())
            }
        }
    }

    /// [`take`](Self::take) by a search of the pairs, from the last back, so that each pair found is chained to the
    /// one found before it.
    ///
    /// Two names are the same when their text is. Text without U+FFFD comes from its own octets alone, so a name is
    /// compared by its decoded octets: by its [`key`], which tells nearly every other name apart in one comparison,
    /// and then by the octets. Text with U+FFFD also comes from octets that are not UTF-8, so the text of each name is
    /// compared with it.
    fn search(&mut self, wanted: &str) -> Values<'_, 'de> {
        let Lists { later, keys, next, .. } = self;
        let (mut place, mut left) = (END, 0);
        let mut take = |at: usize, later: &mut Later<'de>| {
            later.taken = true;
            later.following = place;
            (place, left) = (at, left + 1);
        };
        if wanted.contains(char::REPLACEMENT_CHARACTER) {
            for (at, later) in later.iter_mut().enumerate().skip(*next).rev() {
                if later.name.decode_utf8_lossy() == wanted {
                    take(at, later);
                }
            }
        } else {
            let key = key_of(wanted.as_bytes());
            let unread = keys.get(*next..).unwrap_or_default();
            for (at, &other) in unread.iter().enumerate().rev() {
                if other == key
                    && let Some(later) = later.get_mut(*next + at)
                    && later.name.decodes_to(wanted.as_bytes())
                {
                    take(*next + at, later);
                }
            }
        }
        Values { later, place, left }
    }

    /// [`take`](Self::take) by the chain of the pair at `last`, which the form has read last.
    fn follow(&mut self, last: usize) -> Values<'_, 'de> {
        if !self.chained {
            self.chain(last);
            self.chained = true;
        }
        let later = &mut self.later;
        let place = later.get(last).map_or(END, |later| later.following);
        let (mut at, mut left) = (place, 0);
        while let Some(later) = later.get_mut(at) {
            later.taken = true;
            (at, left) = (later.following, left + 1);
        }
        Values { later, place, left }
    }

    /// Chains each pair from the place `from` on to the next of the same name.
    ///
    /// The pairs are sorted by the [`key`] of their name and then by their place, and pairs of one key whose names are
    /// longer than what a key holds also by the text of the name. So no names make this take longer than a sort of
    /// them.
    fn chain(&mut self, from: usize) {
        let Lists { later, keys, .. } = self;
        let mut order: Vec<(u64, usize)> = (later.iter().zip(&*keys).enumerate().skip(from))
            .map(|(at, (later, &octets))| match later.name.known {
                Known::Text => (octets, at),
                // Two names are the same when their text is, which has U+FFFD for octets that are not UTF-8.
                Known::Octets | Known::Nothing => (key_of(later.name.decode_utf8_lossy().as_bytes()), at),
            })
            .collect();
        order.sort_unstable();
        for same_key in order.chunk_by_mut(|(one, _), (other, _)| one == other) {
            let long = matches!(&*same_key, [(key, _), _, ..] if key >> 56 > 7);
            if long {
                // The places are in order already, and a stable sort keeps them so.
                same_key.sort_by(|&(_, one), &(_, other)| text_at(later, one).cmp(&text_at(later, other)));
            }
            let mut after = None;
            for &(_, at) in same_key.iter().rev() {
                let following = after.filter(|&other| !long || text_at(later, at) == text_at(later, other)).unwrap_or(END);
                if let Some(later) = later.get_mut(at) {
                    later.following = following;
                }
                after = Some(at);
            }
        }
    }
}

/// The text of the name of the pair at `at`.
fn text_at<'a>(later: &'a [Later<'_>], at: usize) -> Option<Cow<'a, str>> {
    later.get(at).map(|later| later.name.decode_utf8_lossy())
}

/// A number that is the same for two names whose decoded octets are the same, and different for nearly every other
/// two: the first seven of the `octets` and how many there are, `len`, up to 255. A search of the pairs then costs one
/// comparison of two words for each pair, and a comparison of two names only where it is likely to hold.
fn key(octets: impl Iterator<Item = u8>, len: usize) -> u64 {
    let len = u8::try_from(len).unwrap_or(u8::MAX);
    octets
        .take(7)
        .enumerate()
        .fold(u64::from(len) << 56, |key, (at, octet)| key | u64::from(octet) << (8 * at))
}

/// The [`key`] of `octets`, read by words that overlap where they are fewer than eight.
fn key_of(octets: &[u8]) -> u64 {
    let len = octets.len();
    let first = match (octets.first_chunk::<8>(), octets.first_chunk::<4>(), octets.last_chunk::<4>(), octets) {
        (Some(word), ..) => u64::from_le_bytes(*word) & (u64::MAX >> 8),
        (_, Some(front), Some(back), _) => u64::from(u32::from_le_bytes(*front)) | u64::from(u32::from_le_bytes(*back)) << (8 * (len - 4)),
        (_, _, _, &[one]) => u64::from(one),
        (_, _, _, &[one, two]) => u64::from(u16::from_le_bytes([one, two])),
        (_, _, _, &[one, two, three]) => u64::from(u32::from_le_bytes([one, two, three, 0])),
        _ => 0,
    };
    first | u64::from(u8::try_from(len).unwrap_or(u8::MAX)) << 56
}

/// The values of the pairs that one list took, in the order written.
pub(crate) struct Values<'a, 'de> {
    /// The pairs after the first list of the form.
    later: &'a [Later<'de>],
    /// The place of the next pair of the list, and no place after the last.
    place: usize,
    /// How many pairs of the list are left.
    left: usize,
}

impl<'de> Iterator for Values<'_, 'de> {
    type Item = Field<'de>;

    fn next(&mut self) -> Option<Field<'de>> {
        let later = self.later.get(self.place)?;
        (self.place, self.left) = (later.following, self.left - 1);
        Some(later.value)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}
