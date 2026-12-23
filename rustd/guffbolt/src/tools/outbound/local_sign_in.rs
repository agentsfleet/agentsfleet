//! Allowlist, sign-in masking, and per-hop header assembly for [`super::local::LocalOutbound`].

use std::collections::BTreeMap;

use reqwest::{Client, Method, Url};

use super::guard;
use super::mask::{masked, token};
use super::{Refused, SignInChoice};
use crate::tools::code;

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

/// A header a host's requests carry.
#[derive(Clone)]
pub(super) struct Carried {
    pub(super) name: String,
    pub(super) value: String,
    /// Whether its value is a credential, masked wherever an answer repeats
    /// it.
    pub(super) secret: bool,
}

/// The secrets a connection to `url` carrying `headers` gives its server: its
/// sign-in, and each secret held that the URL spells out. No other can come
/// back from it, and one hidden for nothing would hide the server's own words.
pub(super) fn carried_secrets(
    secrets: &BTreeMap<String, BTreeMap<String, String>>,
    headers: &[Carried],
    url: &Url,
) -> Vec<String> {
    let spelled = [url.as_str().to_owned(), decoded(url)];
    let in_url = |value: &&String| {
        let mut spelled = spelled.iter();
        !value.is_empty() && spelled.any(|url| url.contains(value.as_str()))
    };
    let held = secrets.values().flat_map(BTreeMap::values).filter(in_url);
    let signed = headers.iter().filter(|header| header.secret);
    held.chain(signed.map(|header| &header.value))
        .cloned()
        .collect()
}

/// `url` with every percent-encoded character read. The form parser decodes
/// them, and reads three characters as its own, so those are encoded first.
fn decoded(url: &Url) -> String {
    let mut kept = url.as_str().to_owned();
    for (own, encoded) in [("+", "%2B"), ("=", "%3D"), ("&", "%26")] {
        kept = kept.replace(own, encoded);
    }
    let read = url::form_urlencoded::parse(kept.as_bytes());
    read.map(|(text, _value)| text).collect()
}

/// `text` with every secret and every sign-in value masked.
pub(super) fn mask_values(
    secrets: &BTreeMap<String, BTreeMap<String, String>>,
    sign_ins: &BTreeMap<String, Vec<Carried>>,
    text: String,
) -> String {
    let held = secrets.values().flat_map(BTreeMap::values);
    let signed = sign_ins.values().flatten().filter(|header| header.secret);
    let tokens = signed
        .clone()
        .filter_map(|header| token(&header.name, &header.value));
    let whole = held.chain(signed.map(|header| &header.value));
    masked(whole.map(String::as_str).chain(tokens).collect(), text)
}

pub(super) fn build_hop(
    client: &Client,
    method: &Method,
    url: &Url,
    headers: &[(String, String)],
    bound: Option<&[Carried]>,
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
                .any(|header| header.name.eq_ignore_ascii_case(name))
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
        for header in sign_in_headers {
            outbound = outbound.header(&header.name, &header.value);
        }
    }
    if let Some(body) = body {
        outbound = outbound.body(body.to_owned());
    }
    Ok(outbound)
}

/// The sign-in bound to `url`'s host. One is bound per host here, so a named
/// choice selects it too.
pub(super) fn sign_in_for<'a>(
    sign_ins: &'a BTreeMap<String, Vec<Carried>>,
    url: &Url,
    choice: &SignInChoice,
) -> Option<&'a [Carried]> {
    if *choice == SignInChoice::Never {
        return None;
    }
    let host = canonical_host(url.host_str().unwrap_or_default());
    if let Some(port) = url.port() {
        let host_port = format!("{host}:{port}");
        return sign_ins.get(&host_port).map(Vec::as_slice);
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

    /// A sign-in header carrying `value`.
    fn signed(value: &str) -> Carried {
        Carried {
            name: "Authorization".into(),
            value: value.into(),
            secret: true,
        }
    }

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
        sign_ins.insert("api.example.com".into(), vec![signed("Bearer tok")]);
        sign_ins.insert("api.example.com:8443".into(), vec![signed("Bearer alt")]);
        let default_url = Url::parse("https://api.example.com/v1").ok().unwrap();
        let non_default = Url::parse("https://api.example.com:9443/v1").ok().unwrap();
        let explicit = Url::parse("https://api.example.com:8443/v1").ok().unwrap();
        assert!(sign_in_for(&sign_ins, &default_url, &SignInChoice::Automatic).is_some());
        assert!(sign_in_for(&sign_ins, &non_default, &SignInChoice::Automatic).is_none());
        assert_eq!(
            sign_in_for(&sign_ins, &explicit, &SignInChoice::Automatic)
                .and_then(|headers| headers.first())
                .map(|header| header.value.as_str()),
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
