//! Compares URIs by their RFC 3986 normal form and maps between IRIs and URIs.

use pct::{AsciiCase, NormalizedKey, Normalizer, Pct, rfc3987};
use std::{collections::HashSet, error::Error};

fn main() -> Result<(), Box<dyn Error>> {
    let paths = ["/%7Euser/caf%c3%a9", "/~user/caf%C3%A9", "/%7euser/caf%C3%A9", "/~user/cafe"];
    let distinct: HashSet<NormalizedKey<&Pct>> = paths.iter().map(|path| Pct::new(path).map(NormalizedKey::new)).collect::<Result<_, _>>()?;
    println!("{} paths, {} after normalization", paths.len(), distinct.len());

    let host = Normalizer::RFC3986.with_ascii_case(AsciiCase::Lower);
    println!("host: {}", Pct::new("ExAmPle%2Ecom")?.normalize_with(&host));

    let uri = rfc3987::to_uri("https://example.com/résumé?q=日本");
    println!("URI: {uri}");
    println!("IRI: {}", rfc3987::to_iri(Pct::new(&uri)?));
    Ok(())
}
