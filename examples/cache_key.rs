//! How do I use URLs as keys of a cache?
//!
//! `/~user` and `/%7Euser` are the same path, and with a `String` as the key they get two entries. `NormalizedKey`
//! compares the normal form of RFC 3986, and it keeps the text as you gave it.
//!
//! Don't take `DecodedKey` for this. It also treats `a%2Fb` and `a/b` as equal, which are two different paths, so one
//! page could be served for the other. Neither of them lowers the case of the host or removes `..`, which is the job of
//! a URL parser.

use pct::{DecodedKey, NormalizedKey, Pct, PctBuf};
use std::{collections::HashMap, error::Error};

fn main() -> Result<(), Box<dyn Error>> {
    let mut cache = HashMap::new();
    for path in ["/~user/caf%C3%A9", "/%7Euser/caf%c3%a9", "/files/a%2Fb", "/files/a/b"] {
        let key = NormalizedKey::new(PctBuf::from_string(path.to_owned())?);
        *cache.entry(key).or_insert(0) += 1;
    }
    assert_eq!(cache.len(), 3);

    let wanted = NormalizedKey::new(PctBuf::from_string("/%7euser/caf%C3%A9".to_owned())?);
    assert_eq!(cache.get(&wanted), Some(&2));

    let (one, two) = (Pct::new("/files/a%2Fb")?, Pct::new("/files/a/b")?);
    assert_ne!(NormalizedKey::new(one), NormalizedKey::new(two));
    assert_eq!(DecodedKey::new(one), DecodedKey::new(two));

    for (path, hits) in &cache {
        println!("{hits} {}", path.get());
    }
    Ok(())
}
