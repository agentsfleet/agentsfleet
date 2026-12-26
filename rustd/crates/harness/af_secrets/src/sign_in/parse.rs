//! Parsing and canonicalisation helpers for [`super::SignIn`].

use std::collections::BTreeSet;
use std::net::Ipv6Addr;

use base64::Engine as _;
use http::header::{HOST, HeaderName, HeaderValue};
use serde_json::{Map, Value};
use url::{Host, Url};
use zeroize::Zeroizing;

use crate::credentials::{FIELD_HOST, FIELD_TOKEN};

use super::{FIELD_HEADERS, FIELD_PASSWORD, FIELD_USERNAME, Refusal, SignInKind};

/// The scheme a bare entry is read under, to extract its host.
const ASSUMED_SCHEME: &str = "https://";

/// The canonical host `entry` names, or `None` when no host can be read from it.
///
/// Accepts a bare hostname/IP (with optional port) or an `http://` / `https://`
/// URL and returns its canonical lowercase hostname (dropping scheme, port,
/// path, and trailing DNS root dot; spelling IPv6 literals without brackets).
/// Refuses non-HTTP(S) schemes, supplied URL credentials (userinfo), and
/// malformed hosts. Idempotent: calling `canonical_host` on its own output
/// (including bare IPv6 literals such as `::1`) returns the exact same host.
#[must_use]
pub fn canonical_host(entry: &str) -> Option<String> {
    if entry.is_empty()
        || entry
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return None;
    }
    if let Ok(ip) = entry.parse::<Ipv6Addr>() {
        return Some(ip.to_string());
    }
    let (has_scheme, authority_source) =
        strip_http_scheme(entry).map_or((false, entry), |rest| (true, rest));
    if authority_source.starts_with('/') || authority_source.starts_with('\\') {
        return None;
    }
    let authority = authority_source
        .split(['/', '\\', '?', '#'])
        .next()
        .unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    // Without an anchored `http://` or `https://` prefix, refuse scheme-like
    // colons (such as `https:\@host`, `https:/host`, `ftp://host`, `https:@host`).
    if !has_scheme && !authority.starts_with('[') && has_non_port_colon(authority) {
        return None;
    }
    let url = if has_scheme {
        Url::parse(entry)
    } else {
        Url::parse(&format!("{ASSUMED_SCHEME}{entry}"))
    };
    let mut parsed = url.ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    let stripped_domain = parsed.domain().map(|domain| {
        let stripped = domain.strip_suffix('.').unwrap_or(domain);
        (stripped.len() != domain.len(), stripped.to_owned())
    });
    if let Some((had_trailing_dot, stripped)) = stripped_domain {
        if stripped.is_empty()
            || stripped.starts_with('.')
            || stripped.ends_with('.')
            || stripped.contains("..")
        {
            return None;
        }
        if had_trailing_dot {
            parsed.set_host(Some(&stripped)).ok()?;
        }
    }
    parsed.host().map(|host| match host {
        Host::Domain(domain) => domain.to_ascii_lowercase(),
        Host::Ipv4(address) => address.to_string(),
        Host::Ipv6(address) => address.to_string(),
    })
}

fn strip_http_scheme(entry: &str) -> Option<&str> {
    for prefix in ["https://", "http://"] {
        if entry.len() >= prefix.len()
            && entry
                .get(..prefix.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
        {
            return entry.get(prefix.len()..);
        }
    }
    None
}

fn has_non_port_colon(authority: &str) -> bool {
    let Some((_, rest)) = authority.split_once(':') else {
        return false;
    };
    rest.is_empty() || rest.len() > 5 || !rest.bytes().all(|b| b.is_ascii_digit())
}

/// Encodes `username:password` as standard base64 for HTTP Basic auth.
pub(crate) fn encode_basic(username: &str, password: &str) -> Zeroizing<String> {
    let pair = Zeroizing::new(format!("{username}:{password}"));
    Zeroizing::new(base64::engine::general_purpose::STANDARD.encode(pair.as_bytes()))
}

pub(super) fn parse_optional_host(fields: &Map<String, Value>) -> Result<Option<String>, Refusal> {
    let Some(raw) = fields.get(FIELD_HOST) else {
        return Ok(None);
    };
    let Some(host_str) = raw.as_str() else {
        return Err(Refusal::InvalidHost);
    };
    if host_str.is_empty()
        || host_str
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return Err(Refusal::InvalidHost);
    }
    canonical_host(host_str)
        .map(Some)
        .ok_or(Refusal::InvalidHost)
}

pub(super) fn parse_token(fields: &Map<String, Value>) -> Result<SignInKind, Refusal> {
    let Some(token) = fields.get(FIELD_TOKEN).and_then(Value::as_str) else {
        return Err(Refusal::EmptyValue);
    };
    if token.is_empty() {
        return Err(Refusal::EmptyValue);
    }
    let candidate = Zeroizing::new(format!("Bearer {token}"));
    if HeaderValue::from_str(candidate.as_str()).is_err() {
        return Err(Refusal::InvalidHeaderValue);
    }
    Ok(SignInKind::Token(Zeroizing::new(token.to_owned())))
}

pub(super) fn parse_basic(fields: &Map<String, Value>) -> Result<SignInKind, Refusal> {
    let Some(username) = fields.get(FIELD_USERNAME).and_then(Value::as_str) else {
        return Err(Refusal::EmptyValue);
    };
    let Some(password) = fields.get(FIELD_PASSWORD).and_then(Value::as_str) else {
        return Err(Refusal::EmptyValue);
    };
    if username.is_empty() || password.is_empty() {
        return Err(Refusal::EmptyValue);
    }
    if username.contains(':')
        || username
            .bytes()
            .chain(password.bytes())
            .any(|byte| byte.is_ascii_control())
    {
        return Err(Refusal::InvalidHeaderValue);
    }
    Ok(SignInKind::Basic {
        username: Zeroizing::new(username.to_owned()),
        password: Zeroizing::new(password.to_owned()),
    })
}

pub(super) fn parse_headers(fields: &Map<String, Value>) -> Result<SignInKind, Refusal> {
    let Some(map) = fields.get(FIELD_HEADERS).and_then(Value::as_object) else {
        return Err(Refusal::EmptyHeaders);
    };
    if map.is_empty() {
        return Err(Refusal::EmptyHeaders);
    }
    let mut seen_lower = BTreeSet::new();
    let mut pairs = Vec::with_capacity(map.len());
    for (raw_name, raw_value) in map {
        let Ok(parsed_name) = HeaderName::from_bytes(raw_name.as_bytes()) else {
            return Err(Refusal::InvalidHeaderName);
        };
        if parsed_name == HOST {
            return Err(Refusal::ForbiddenHostHeader);
        }
        if !seen_lower.insert(parsed_name.as_str().to_owned()) {
            return Err(Refusal::InvalidHeaderName);
        }
        let Some(value) = raw_value.as_str() else {
            return Err(Refusal::EmptyValue);
        };
        if value.is_empty() {
            return Err(Refusal::EmptyValue);
        }
        if HeaderValue::from_str(value).is_err() {
            return Err(Refusal::InvalidHeaderValue);
        }
        pairs.push((raw_name.clone(), Zeroizing::new(value.to_owned())));
    }
    Ok(SignInKind::Headers(pairs))
}
