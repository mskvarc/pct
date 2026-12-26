//! The lists of a form: the values of the pairs that share a name.

use crate::form::Field;
use alloc::{borrow::Cow, vec, vec::Vec};

/// The pairs that come after the first list of a form. A list finds the later values of its name here, and the
/// form finds which of its pairs a list has taken.
///
/// The pairs are sorted once, so a form with many names that are all lists costs `n log n` and not `n` for each name.
pub(crate) struct Lists<'de> {
    /// The pairs, ordered by name and then by place.
    later: Vec<Later<'de>>,
    /// For each place, whether a list took the pair there.
    taken: Vec<bool>,
    /// The place of the pair that the form reads next.
    next: usize,
}

/// A pair that comes after the first list of a form.
struct Later<'de> {
    /// The name, as the text that the type sees.
    name: Cow<'de, str>,
    /// How many pairs lie between the first list and this pair.
    place: usize,
    /// The value.
    value: Field<'de>,
}

impl<'de> Lists<'de> {
    /// Orders `pairs`, the pairs that the form has not read when its first list is asked for.
    pub(crate) fn new(pairs: impl Iterator<Item = (Field<'de>, Field<'de>)>) -> Lists<'de> {
        let mut later: Vec<_> = pairs
            .enumerate()
            .map(|(place, (name, value))| Later {
                name: name.decode_utf8_lossy(),
                place,
                value,
            })
            .collect();
        later.sort_unstable_by(|a, b| (&a.name, a.place).cmp(&(&b.name, b.place)));
        Lists {
            taken: vec![false; later.len()],
            later,
            next: 0,
        }
    }

    /// Steps over the pair that the form reads next, and tells whether a list took it.
    pub(crate) fn step(&mut self) -> bool {
        let taken = self.taken.get(self.next).is_some_and(|&taken| taken);
        self.next += 1;
        taken
    }

    /// Takes the pairs named `name` that the form has not read, and gives their values in the order written. The
    /// iterator knows how many they are, so the list is allocated once.
    pub(crate) fn take(&mut self, name: &str) -> impl Iterator<Item = Field<'de>> {
        let start = self.later.partition_point(|later| (&*later.name, later.place) < (name, self.next));
        let rest = self.later.get(start..).unwrap_or_default();
        let named = rest.get(..rest.iter().take_while(|later| later.name == name).count()).unwrap_or_default();
        for later in named {
            if let Some(taken) = self.taken.get_mut(later.place) {
                *taken = true;
            }
        }
        named.iter().map(|later| later.value)
    }
}
