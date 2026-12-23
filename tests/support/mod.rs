//! A header field parameter splitter for the tests, which stands in for the header parser that owns that job.

/// The parameters of `field` after its first `;`: each name, trimmed, and its value as written, quotes included.
pub(crate) fn params(field: &str) -> Vec<(String, String)> {
    let mut params = Vec::new();
    let mut rest = field.split_once(';').map_or("", |(_, rest)| rest);
    while !rest.is_empty() {
        let (name, after) = rest.split_once('=').unwrap_or((rest, ""));
        let after = after.trim_start();
        let end = if after.starts_with('"') {
            let close = after.char_indices().skip(1).scan(false, |escaped, (at, c)| {
                let found = (c == '"' && !*escaped).then_some(at);
                *escaped = c == '\\' && !*escaped;
                Some(found)
            });
            close.flatten().next().map_or(after.len(), |at| at + 1)
        } else {
            after.find(';').unwrap_or(after.len())
        };
        let (value, tail) = after.split_at(end);
        params.push((name.trim().to_owned(), value.trim().to_owned()));
        rest = tail.trim_start().strip_prefix(';').unwrap_or(tail);
    }
    params
}

/// `value` with quoted-string syntax removed: the quotes and each backslash before a character.
pub(crate) fn unquote(value: &str) -> String {
    let Some(inner) = value.strip_prefix('"').and_then(|inner| inner.strip_suffix('"')) else {
        return value.to_owned();
    };
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        out.extend(if c == '\\' { chars.next() } else { Some(c) });
    }
    out
}
