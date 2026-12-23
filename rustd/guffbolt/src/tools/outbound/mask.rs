//! Hiding a credential in text a model may read.

/// What stands where a credential was.
const MASKED: &str = "[masked]";

/// The headers whose value is a scheme, then what it signs in with.
const SIGN_INS: [&str; 2] = ["authorization", "proxy-authorization"];
/// The schemes a proxy or a platform also reads from a header of its own.
const SCHEMES: [&str; 2] = ["bearer", "basic"];

/// The token alone of the header `name: value`, when a scheme comes before it:
/// a server may quote it without its scheme. Any word is a scheme in a sign-in
/// header, and one of [`SCHEMES`] is in every other.
pub(crate) fn token<'v>(name: &str, value: &'v str) -> Option<&'v str> {
    let (scheme, token) = value.split_once(' ')?;
    let listed = |known: &[&str], said: &str| {
        let mut known = known.iter();
        known.any(|known| known.eq_ignore_ascii_case(said))
    };
    (listed(&SIGN_INS, name) || listed(&SCHEMES, scheme)).then_some(token)
}

/// `value` as JSON text spells it, when that is not how it reads: a server
/// that answers in JSON quotes it so.
fn escaped(value: &str) -> Option<String> {
    let quoted = serde_json::to_string(value).ok()?;
    let inner = quoted.strip_prefix('"')?.strip_suffix('"')?;
    (inner != value).then(|| inner.to_owned())
}

/// `text` with each of `secrets` replaced by [`MASKED`], as it reads and as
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

    /// `text` with what the secret header `name: value` holds masked.
    fn hidden(name: &str, value: &str, text: &str) -> String {
        let secrets = std::iter::once(value).chain(token(name, value));
        masked(secrets.collect(), text.to_owned())
    }

    #[test]
    fn a_sign_ins_token_is_masked_alone_whatever_scheme_comes_before_it() {
        for (name, scheme) in [
            ("Authorization", "Bearer"),
            ("authorization", "ApiKey"),
            ("Proxy-Authorization", "SSWS"),
            ("X-Serverless-Authorization", "Bearer"),
            ("x-proxy", "basic"),
        ] {
            let value = format!("{scheme} ghp_x1");
            let masked = |text| hidden(name, &value, text);
            assert_eq!(masked("sent ghp_x1"), "sent [masked]", "{name}: {scheme}");
            assert_eq!(masked(&value), "[masked]", "{name}: {scheme}");
        }
    }

    #[test]
    fn a_secret_of_two_words_in_any_other_header_is_masked_whole_alone() {
        let masked = |text| hidden("x-client", "acme bot", text);

        assert_eq!(masked("a bot for all"), "a bot for all");
        assert_eq!(masked("sent acme bot"), "sent [masked]");
    }

    #[test]
    fn a_secret_is_masked_as_json_text_spells_it() {
        let value = "pa\"ss\\word\n";
        let body = serde_json::json!({ "sent": value }).to_string();

        assert_eq!(hidden("x-key", value, &body), r#"{"sent":"[masked]"}"#);
    }
}
