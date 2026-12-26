//! The lists of a form: the values of the pairs that share a name.

use crate::{form::Field, scan::split::Known};
use alloc::{borrow::Cow, collections::BTreeMap, vec::Vec};

/// How many lists search the pairs for their name before the pairs are indexed by name.
///
/// A search compares one word for each pair. The index decodes each name and puts its text in a map, which costs as
/// much as many searches, so a struct with a few lists is better off without it. The bound is low because what has more
/// lists than a struct is a map of lists, whose every name is one: each search before the index is then work that the
/// index does again.
pub(crate) const SEARCHES: usize = 8;

/// The pairs that come after the first list of a form. The form reads on from here, and a list takes the later pairs
/// of its name here, which the form then skips.
///
/// The form is split once: the first list moves the pairs that are left out of the iterator. A list searches them for
/// its name, and after [`SEARCHES`] lists they are indexed, so a form with many names that are all lists costs
/// `n log n` and not `n` for each name.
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
    /// The first place of each name from `next` on as it was when the pairs were indexed, by the text that the type
    /// sees. The places after it are chained through the pairs.
    index: Option<BTreeMap<(u64, Cow<'de, str>), usize>>,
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
    /// found, and among all of them once they are indexed.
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
            Known::Octets | Known::Text => key(name.bytes.iter().copied(), name.bytes.len()),
        });
        Lists {
            keys: keys.collect(),
            later,
            next: 0,
            searches: 0,
            index: None,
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

    /// Takes the pairs that the form has not read and that have the name of `name`, and gives their values in the
    /// order written. The iterator knows how many they are, so the list is allocated once.
    pub(crate) fn take(&mut self, name: Field<'de>) -> Values<'_, 'de> {
        let wanted = name.decode_utf8_lossy();
        if self.searches < SEARCHES {
            self.searches += 1;
            self.search(&wanted)
        } else {
            self.look_up(&wanted)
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
            let key = key(wanted.bytes(), wanted.len());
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

    /// [`take`](Self::take) by the index, which is built for the first list that asks for it. The chain of a name
    /// starts where the index was built, so the pairs that the form has read since are stepped over.
    fn look_up(&mut self, wanted: &str) -> Values<'_, 'de> {
        let Lists { later, next, index, .. } = self;
        let index = index.get_or_insert_with(|| {
            let mut first = BTreeMap::new();
            // From the last pair back, so that the place a name had before is the one that follows.
            for (at, later) in later.iter_mut().enumerate().skip(*next).rev() {
                let text = later.name.decode_utf8_lossy();
                later.following = first.insert((key(text.bytes(), text.len()), text), at).unwrap_or(END);
            }
            first
        });
        let index: &BTreeMap<(u64, Cow<'_, str>), usize> = index;
        let entry = (key(wanted.bytes(), wanted.len()), Cow::Borrowed(wanted));
        let mut place = index.get(&entry).copied().unwrap_or(END);
        while place < *next {
            place = later.get(place).map_or(END, |later| later.following);
        }
        let (mut at, mut left) = (place, 0);
        while let Some(later) = later.get_mut(at) {
            later.taken = true;
            (at, left) = (later.following, left + 1);
        }
        Values { later, place, left }
    }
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
