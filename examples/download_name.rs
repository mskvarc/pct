//! How do I save a download under the name in its header?
//!
//! `Content-Disposition` can have a `filename` and a `filename*`, and the second one can hold any character. `prefer`
//! takes it if it decodes, and the first one otherwise. Your HTTP library splits the header into these parameters.
//!
//! The name comes from the server. It can be `../../.bashrc`, also with the `/` as an escape, so check it after
//! decoding and never before.

use pct::rfc8187;

/// The part of `name` after the last `/` or `\`, or "download" if that is no name for a file.
///
/// Windows also reserves names such as `CON` and `NUL`, which a program for Windows has to refuse too.
fn safe_name(name: &str) -> &str {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let refused = matches!(last, "" | "." | "..") || last.chars().any(|c| c.is_control() || c == ':');
    if refused { "download" } else { last }
}

/// The name to save under, from the values of `filename` and `filename*`.
fn download_name(plain: Option<&str>, extended: Option<&str>) -> String {
    let name = rfc8187::prefer(plain, extended).unwrap_or_default();
    safe_name(&name).to_owned()
}

fn main() {
    let name = download_name(Some("EURO rates.pdf"), Some("UTF-8''%e2%82%ac%20rates.pdf"));
    assert_eq!(name, "€ rates.pdf");
    println!("{name}");

    // `%FF` isn't UTF-8, so the plain name is used.
    assert_eq!(download_name(Some("rates.pdf"), Some("UTF-8''%FF.pdf")), "rates.pdf");

    assert_eq!(download_name(None, Some("UTF-8''..%2F..%2F.bashrc")), ".bashrc");
    assert_eq!(download_name(None, Some("UTF-8''..")), "download");
    assert_eq!(download_name(None, None), "download");
}
