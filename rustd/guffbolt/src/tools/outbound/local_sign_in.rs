//! Allowlist, sign-in masking, and per-hop header assembly for [`super::local::LocalOutbound`].

use std::collections::BTreeMap;

use reqwest::{Client, Method, Url};

use super::guard;
use super::{Refused, SignInChoice};
use crate::tools::code;

const MASKED: &str = "[masked]";

/// The hosts a request may go to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Allowlist {
    /// Any host.
    Any,
    /// These hosts, and their subdomains.
    Hosts(Vec<String>),
}

impl Allowlist {
    /// Whether `host` is allowed.
    #[must_use]
    pub fn allows(&self, host: &str) -> bool {
        match self {
            Self::Any => true,
            Self::Hosts(hosts) => {
                let host = canonical_host(host);
                if host.is_empty() {
                    return false;
                }
                hosts.iter().any(|raw| {
                    let allowed = canonical_host(raw);
                    if allowed.is_empty() || allowed.starts_with('.') {
                        return false;
                    }
                    host == allowed
                        || host
                            .strip_suffix(allowed.as_str())
                            .is_some_and(|prefix| prefix.ends_with('.'))
                })
            }
        }
    }
}

pub(super) fn canonical_host(raw: &str) -> String {
    raw.trim().trim_end_matches('.').to_ascii_lowercase()
}

pub(super) fn mask_values(
    secrets: &BTreeMap<String, BTreeMap<String, String>>,
    sign_ins: &BTreeMap<String, Vec<(String, String)>>,
    text: String,
) -> String {
    let mut values: Vec<&str> = secrets
        .values()
        .flat_map(BTreeMap::values)
        .map(String::as_str)
        .collect();
    for pairs in sign_ins.values() {
        for (_name, value) in pairs {
            values.push(value.as_str());
            if let Some(rest) = value
                .strip_prefix("Bearer ")
                .or_else(|| value.strip_prefix("Basic "))
            {
                values.push(rest);
            }
        }
    }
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
    while cursor < text.len() {
        let rest = text.get(cursor..).unwrap_or_default();
        if let Some(secret) = values.iter().find(|s| rest.starts_with(*s)) {
            if !matched_any {
                out.reserve(text.len());
                out.push_str(text.get(..cursor).unwrap_or_default());
                matched_any = true;
            }
            out.push_str(MASKED);
            cursor += secret.len();
        } else if let Some(ch) = rest.chars().next() {
            if matched_any {
                out.push(ch);
            }
            cursor += ch.len_utf8();
        } else {
            break;
        }
    }
    if matched_any { out } else { text }
}

pub(super) fn build_hop(
    client: &Client,
    method: &Method,
    url: &Url,
    headers: &[(String, String)],
    bound: Option<&[(String, String)]>,
    body: Option<&str>,
) -> Result<reqwest::RequestBuilder, Refused> {
    let mut outbound = client.request(method.clone(), url.clone());
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("host") {
            return Err(Refused::new(
                code::INVALID_ARGUMENTS,
                "header Host cannot be sent",
            ));
        }
        if let Some(sign_in_headers) = bound
            && sign_in_headers
                .iter()
                .any(|(bound_name, _)| bound_name.eq_ignore_ascii_case(name))
        {
            return Err(Refused::new(
                code::CREDENTIAL_HEADER_CONFLICT,
                format!("header {name} conflicts with this host's configured sign-in"),
            ));
        }
        let header_name =
            reqwest::header::HeaderName::from_bytes(name.as_bytes()).map_err(|_invalid| {
                Refused::new(
                    code::INVALID_ARGUMENTS,
                    format!("invalid header name {name}"),
                )
            })?;
        let header_value = reqwest::header::HeaderValue::from_str(value).map_err(|_invalid| {
            Refused::new(
                code::INVALID_ARGUMENTS,
                format!("invalid header value for {name}"),
            )
        })?;
        outbound = outbound.header(header_name, header_value);
    }
    if let Some(sign_in_headers) = bound {
        for (name, value) in sign_in_headers {
            outbound = outbound.header(name, value);
        }
    }
    if let Some(body) = body {
        outbound = outbound.body(body.to_owned());
    }
    Ok(outbound)
}

pub(super) fn sign_in_for<'a>(
    sign_ins: &'a BTreeMap<String, Vec<(String, String)>>,
    url: &Url,
    choice: SignInChoice,
) -> Option<&'a [(String, String)]> {
    if choice == SignInChoice::Never {
        return None;
    }
    let host = canonical_host(url.host_str().unwrap_or_default());
    if let Some(port) = url.port() {
        let host_port = format!("{host}:{port}");
        if let Some(found) = sign_ins.get(&host_port) {
            return Some(found.as_slice());
        }
        if port != 443 {
            return None;
        }
    }
    sign_ins.get(&host).map(Vec::as_slice)
}

pub(super) fn unreached(failure: reqwest::Error) -> Refused {
    guard::denied(&failure).cloned().map_or_else(
        || {
            Refused::new(
                code::UPSTREAM_UNREACHABLE,
                failure.without_url().to_string(),
            )
        },
        Refused::from,
    )
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test URL literals are statically valid")]
mod tests {
    use super::*;

    #[test]
    fn allowlist_normalizes_trailing_dots_and_ignores_empty_or_leading_dot() {
        let list = Allowlist::Hosts(vec![
            String::new(),
            ".".into(),
            ".example.com".into(),
            "Api.Example.COM.".into(),
        ]);
        assert!(!list.allows(""));
        assert!(!list.allows("."));
        assert!(!list.allows("other.example.com"));
        assert!(list.allows("api.example.com."));
        assert!(list.allows("sub.api.example.com"));
    }

    #[test]
    fn sign_in_for_binds_bare_host_to_default_https_port_only() {
        let mut sign_ins = BTreeMap::new();
        sign_ins.insert(
            "api.example.com".into(),
            vec![("Authorization".into(), "Bearer tok".into())],
        );
        sign_ins.insert(
            "api.example.com:8443".into(),
            vec![("Authorization".into(), "Bearer alt".into())],
        );
        let default_url = Url::parse("https://api.example.com/v1").ok().unwrap();
        let non_default = Url::parse("https://api.example.com:9443/v1").ok().unwrap();
        let explicit = Url::parse("https://api.example.com:8443/v1").ok().unwrap();
        assert!(sign_in_for(&sign_ins, &default_url, SignInChoice::Automatic).is_some());
        assert!(sign_in_for(&sign_ins, &non_default, SignInChoice::Automatic).is_none());
        assert_eq!(
            sign_in_for(&sign_ins, &explicit, SignInChoice::Automatic)
                .and_then(|pairs| pairs.first())
                .map(|(_, value)| value.as_str()),
            Some("Bearer alt")
        );
    }

    #[test]
    fn mask_values_does_not_corrupt_sentinel_with_shorter_secret() {
        let mut secrets = BTreeMap::new();
        let mut group = BTreeMap::new();
        group.insert("a".into(), "supersecret".into());
        group.insert("b".into(), "mask".into());
        secrets.insert("k".into(), group);
        let out = mask_values(&secrets, &BTreeMap::new(), "x supersecret mask y".into());
        assert_eq!(out, "x [masked] [masked] y");
    }

    #[test]
    #[expect(
        clippy::disallowed_methods,
        reason = "unit test builds an inert reqwest client without performing network IO"
    )]
    fn build_hop_rejects_invalid_header_name_and_value() {
        let client = Client::builder().build().ok().unwrap();
        let url = Url::parse("https://api.example.com/v1").ok().unwrap();
        let bad_name = build_hop(
            &client,
            &Method::GET,
            &url,
            &[("bad name".into(), "ok".into())],
            None,
            None,
        );
        assert_eq!(
            bad_name.err().map(|r| r.code),
            Some(code::INVALID_ARGUMENTS)
        );
        let bad_val = build_hop(
            &client,
            &Method::GET,
            &url,
            &[("X-Test".into(), "line1\r\nline2".into())],
            None,
            None,
        );
        assert_eq!(bad_val.err().map(|r| r.code), Some(code::INVALID_ARGUMENTS));
    }
}
