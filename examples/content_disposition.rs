//! Reads the filename of a `Content-Disposition` header field: `filename*` when it decodes, `filename` otherwise, and
//! a MIME filename split into RFC 2231 sections.

use pct::{
    rfc2231::{self, Assembler},
    rfc8187::{self, ExtValue},
};
use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let plain = Some("EURO rates.pdf");
    let extended = Some("UTF-8''%e2%82%ac%20rates.pdf");
    println!("HTTP filename: {:?}", rfc8187::prefer(plain, extended));

    let value = ExtValue::try_from("iso-8859-1'en'%A3%20rates")?;
    println!("charset {}, language {:?}: {}", value.charset().as_str(), value.language_raw(), value.decode()?);

    let mut assembler = Assembler::new();
    assembler.push("filename*1*", "%A4.txt")?;
    assembler.push("filename*0*", "UTF-8'de'Gr%C3%BC%C3")?;
    for param in assembler.finish() {
        let param = param?;
        println!("MIME {}: {}", param.attribute(), param.decode()?);
    }

    println!("encoded: filename*={}", rfc8187::encode("naïve résumé.txt", None));
    for section in rfc2231::encode("filename", "naïve résumé.txt", None, 12)? {
        println!("section: {section}");
    }
    Ok(())
}
