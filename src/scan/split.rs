//! Splitting a form into its sequences: where each one ends, where its name ends, and whether its name and its value
//! are their own decoded octets and their own decoded text.
//!
//! [`sequence`] reads a byte at a time and is exact. It is the splitter of the portable backend and the reference that
//! the vector backends are tested against. Those find the marks of up to 64 bytes at once and keep them, so that a
//! sequence costs a few operations on four masks.

/// What a scan knows of a name or a value. It may know less than holds, and never claims what does not hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Known {
    /// Nothing: the bytes may hold anything.
    Nothing,
    /// The bytes hold no `%` and no `+`, which are all that decoding changes, so they are their own decoded octets.
    Octets,
    /// The bytes hold no `%`, no `+` and nothing but ASCII, so they are their own decoded text.
    Text,
}

/// One sequence of a form, the bytes between two `&`, as a scan found it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sequence {
    /// The length of the sequence: where its `&` is, or the end of the input.
    pub(crate) end: usize,
    /// The length of its name: where its first `=` is, or `end` in a sequence without one.
    pub(crate) name: usize,
    /// What is known of the name.
    pub(crate) name_is: Known,
    /// What is known of the value.
    pub(crate) value_is: Known,
}

/// The first sequence of `rest`, read a byte at a time. It knows all that holds of the name and of the value.
pub(crate) fn sequence(rest: &[u8]) -> Sequence {
    let mut found = Sequence {
        end: rest.len(),
        name: rest.len(),
        name_is: Known::Text,
        value_is: Known::Text,
    };
    let mut in_name = true;
    for (at, &byte) in rest.iter().enumerate() {
        let known = if in_name { &mut found.name_is } else { &mut found.value_is };
        match byte {
            b'&' => {
                found.end = at;
                break;
            }
            b'=' if in_name => {
                found.name = at;
                in_name = false;
            }
            b'%' | b'+' => *known = Known::Nothing,
            0x80.. => *known = (*known).min(Known::Octets),
            _ => {}
        }
    }
    found.name = found.name.min(found.end);
    found
}
