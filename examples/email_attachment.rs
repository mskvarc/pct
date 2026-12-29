//! How do I read the file name of an e-mail attachment that is split into parts?
//!
//! E-mail splits a long name into `filename*0*`, `filename*1*` and so on. Give all parameters of the header to an
//! `Assembler`, in any order. Your mail parser splits the header into them and removes the quotes.
//!
//! Don't decode the parts one by one, because a character can start in one and end in the next. And don't give up when
//! they can't be joined, because many senders add a plain `filename` for that case.

use pct::rfc2231::Assembler;

/// The file name in `params`: the one in parts if it can be joined and decoded, and the plain one otherwise.
fn attachment_name(params: &[(&str, &str)]) -> Option<String> {
    let mut assembler = Assembler::new();
    for (name, value) in params {
        // This fails after 1,000 parameters in parts, which is far more than a real message has.
        assembler.push(name, value).ok()?;
    }
    let joined = assembler
        .finish()
        .flatten()
        .find(|param| param.attribute().eq_ignore_ascii_case("filename"))
        .and_then(|param| param.decode().ok().map(String::from));
    let plain = || params.iter().find(|(name, _)| name.eq_ignore_ascii_case("filename"));
    joined.or_else(|| plain().map(|(_, value)| (*value).to_owned()))
}

fn main() {
    // The `ä` is `%C3%A4`, and the two halves are in different parts.
    let split = [
        ("filename*1*", "%A4rz%20"),
        ("filename*0*", "UTF-8''Rechnung%20M%C3"),
        ("filename*2", "2026.pdf"),
        ("filename", "Rechnung.pdf"),
    ];
    let name = attachment_name(&split);
    assert_eq!(name.as_deref(), Some("Rechnung März 2026.pdf"));
    println!("{name:?}");

    // The first part is missing, so the plain name is used.
    let broken = [("filename*1*", "%A4rz.pdf"), ("filename", "Rechnung.pdf")];
    assert_eq!(attachment_name(&broken).as_deref(), Some("Rechnung.pdf"));

    // The sender chose the name. The example `download_name` shows how to check it before you save the file.
}
