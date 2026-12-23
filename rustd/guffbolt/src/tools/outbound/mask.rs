//! Hiding a credential in text a model may read.

/// What stands where a credential was.
const MASKED: &str = "[masked]";

/// What a header's `value` holds that must not be read back: the whole of it,
/// and the token alone when a scheme comes first, since a server may quote
/// either.
pub(crate) fn credentials(value: &str) -> impl Iterator<Item = &str> {
    let token = value
        .strip_prefix("Bearer ")
        .or_else(|| value.strip_prefix("Basic "));
    std::iter::once(value).chain(token)
}

/// `text` with each of `values` replaced by [`MASKED`].
pub(crate) fn masked(mut values: Vec<&str>, text: String) -> String {
    values.retain(|secret| !secret.is_empty());
    if values.is_empty() {
        return text;
    }
    values.sort_unstable_by_key(|secret| std::cmp::Reverse(secret.len()));
    values.dedup();
    // Single-pass leftmost-longest scan so emitted `[masked]` sentinels are
    // never rescanned and corrupted by shorter secrets (e.g. `"mask"`).
    let mut out = String::new();
    let mut cursor = 0;
    let mut matched_any = false;
    while let Some(rest) = text.get(cursor..)
        && let Some(ch) = rest.chars().next()
    {
        if let Some(secret) = values.iter().find(|s| rest.starts_with(*s)) {
            if !matched_any {
                out.reserve(text.len());
                out.push_str(text.get(..cursor).unwrap_or_default());
                matched_any = true;
            }
            out.push_str(MASKED);
            cursor += secret.len();
        } else {
            if matched_any {
                out.push(ch);
            }
            cursor += ch.len_utf8();
        }
    }
    if matched_any { out } else { text }
}
