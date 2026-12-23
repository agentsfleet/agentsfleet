//! Hiding a credential in text a model may read.

use aho_corasick::{AhoCorasick, MatchKind};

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

/// Finds a set of secrets in a text, as each reads and as JSON text spells it.
/// `None` when they are too long to search for: every text then counts as
/// quoting one.
pub(crate) struct Mask(Option<AhoCorasick>);

impl Mask {
    pub(crate) fn new<'s>(secrets: impl IntoIterator<Item = &'s str>) -> Self {
        let mut values = Vec::new();
        for secret in secrets.into_iter().filter(|secret| !secret.is_empty()) {
            values.extend(escaped(secret));
            values.push(secret.to_owned());
        }
        // Leftmost-longest, so a secret that holds another is masked whole.
        let mut matcher = AhoCorasick::builder();
        matcher.match_kind(MatchKind::LeftmostLongest);
        Self(matcher.build(values).ok())
    }

    /// Whether `text` quotes a secret.
    pub(crate) fn quoted_in(&self, text: &str) -> bool {
        self.0.as_ref().is_none_or(|matcher| matcher.is_match(text))
    }

    /// `text` with every secret in it replaced by [`MASKED`].
    pub(crate) fn hide(&self, text: String) -> String {
        if !self.quoted_in(&text) {
            return text;
        }
        self.0.as_ref().map_or_else(
            || MASKED.to_owned(),
            |matcher| matcher.replace_all(&text, &vec![MASKED; matcher.patterns_len()]),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` with what the secret header `name: value` holds masked.
    fn hidden(name: &str, value: &str, text: &str) -> String {
        let secrets = std::iter::once(value).chain(token(name, value));
        Mask::new(secrets).hide(text.to_owned())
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
