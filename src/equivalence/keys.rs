//! Map keys that compare percent-encoded strings by an equivalence other than identity.

use crate::Pct;
use core::{
    borrow::Borrow,
    cmp::Ordering,
    hash::{Hash, Hasher},
};

/// Defines a key type that compares, orders and hashes a [`Pct`] by one equivalence: its doc, its name, what the
/// equivalence compares, and the three methods of [`Pct`] that implement it.
macro_rules! key {
    ($(#[$doc:meta])* $name:ident, $by:literal, $eq:ident, $cmp:ident, $hash:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, Default)]
        pub struct $name<T>(T);

        impl<T> $name<T> {
            #[doc = concat!("`value`, compared by ", $by, ".")]
            #[must_use]
            pub const fn new(value: T) -> $name<T> {
                $name(value)
            }

            /// The wrapped value, as it was given.
            #[must_use]
            pub const fn get(&self) -> &T {
                &self.0
            }

            /// The wrapped value, given back.
            #[must_use]
            pub fn into_inner(self) -> T {
                self.0
            }
        }

        // The comparison traits are written by hand because they compare by the equivalence, which no derive does.
        impl<T: Borrow<Pct>> PartialEq for $name<T> {
            fn eq(&self, other: &$name<T>) -> bool {
                self.0.borrow().$eq(other.0.borrow())
            }
        }

        impl<T: Borrow<Pct>> Eq for $name<T> {}

        impl<T: Borrow<Pct>> PartialOrd for $name<T> {
            fn partial_cmp(&self, other: &$name<T>) -> Option<Ordering> {
                Some(self.cmp(other))
            }
        }

        impl<T: Borrow<Pct>> Ord for $name<T> {
            fn cmp(&self, other: &$name<T>) -> Ordering {
                self.0.borrow().$cmp(other.0.borrow())
            }
        }

        impl<T: Borrow<Pct>> Hash for $name<T> {
            fn hash<H: Hasher>(&self, state: &mut H) {
                self.0.borrow().$hash(state);
            }
        }
    };
}

key! {
    /// A [`Pct`] (or anything that borrows as one) compared, ordered and hashed by its RFC 3986 normal form.
    ///
    /// ```
    /// use pct::{NormalizedKey, Pct};
    /// use std::collections::HashSet;
    ///
    /// let mut seen = HashSet::new();
    /// seen.insert(NormalizedKey::new(Pct::new("%7euser")?));
    /// assert!(seen.contains(&NormalizedKey::new(Pct::new("~user")?)));
    /// # Ok::<(), pct::Error>(())
    /// ```
    NormalizedKey, "its RFC 3986 normal form", eq_normalized, cmp_normalized, hash_normalized
}

key! {
    /// A [`Pct`] (or anything that borrows as one) compared, ordered and hashed by its decoded octets.
    ///
    /// ```
    /// use pct::{DecodedKey, Pct};
    ///
    /// assert_eq!(DecodedKey::new(Pct::new("a%2Fb")?), DecodedKey::new(Pct::new("a/b")?));
    /// # Ok::<(), pct::Error>(())
    /// ```
    DecodedKey, "its decoded octets", eq_decoded, cmp_decoded, hash_decoded
}
