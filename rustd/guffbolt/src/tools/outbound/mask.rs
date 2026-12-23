//! Hiding a credential in text a model may read.

/// What stands where a credential was.
const MASKED: &str = "[masked]";

/// What a secret `value` holds that must not be read back: the whole of it,
/// and its token alone when a scheme such as `Bearer` comes first, since a
/// server may quote either. A value of more than two words is no scheme and
/// its token.
pub(crate) fn credentials(value: &str) -> impl Iterator<Item = &str> {
    let token = value.split_once(' ').map(|(_scheme, token)| token);
    std::iter::once(value).chain(token.filter(|token| !token.contains(' ')))
}

/// `value` as JSON text spells it, when that is not how it reads: a server
/// that answers in JSON quotes it so.
fn escaped(value: &str) -> Option<String> {
    let quoted = serde_json::to_string(value).ok()?;
    let inner = quoted.strip_prefix('"')?.strip_suffix('"')?;
    (inner != value).then(|| inner.to_owned())
}

/// `text` with each of `values` replaced by [`MASKED`], as it reads and as
/// JSON text spells it.
pub(crate) fn masked(secrets: Vec<&str>, text: String) -> String {
    let spelled: Vec<String> = secrets.iter().filter_map(|value| escaped(value)).collect();
    let mut values: Vec<&str> = secrets;
    values.extend(spelled.iter().map(String::as_str));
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

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` with what a secret `value` holds masked.
    fn hidden(value: &str, text: &str) -> String {
        masked(credentials(value).collect(), text.to_owned())
    }

    #[test]
    fn a_token_is_masked_alone_whatever_scheme_comes_before_it() {
        for scheme in ["Bearer", "bearer", "Basic", "token"] {
            let value = format!("{scheme} ghp_x1");
            assert_eq!(hidden(&value, "sent ghp_x1"), "sent [masked]", "{scheme}");
            assert_eq!(hidden(&value, &value), "[masked]", "{scheme}");
        }
    }

    #[test]
    fn a_secret_of_several_words_is_masked_whole_and_not_by_its_last_ones() {
        let value = "correct horse battery";

        assert_eq!(hidden(value, "a horse battery"), "a horse battery");
        assert_eq!(hidden(value, "is correct horse battery"), "is [masked]");
    }

    #[test]
    fn a_secret_is_masked_as_json_text_spells_it() {
        let value = "pa\"ss\\word\n";
        let body = serde_json::json!({ "sent": value }).to_string();

        assert_eq!(hidden(value, &body), r#"{"sent":"[masked]"}"#);
    }
}
