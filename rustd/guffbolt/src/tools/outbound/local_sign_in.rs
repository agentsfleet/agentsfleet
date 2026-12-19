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
                let host = host.to_ascii_lowercase();
                hosts.iter().any(|allowed| {
                    let allowed = allowed.to_ascii_lowercase();
                    host == allowed || host.ends_with(&format!(".{allowed}"))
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
    values.sort_unstable_by_key(|secret| std::cmp::Reverse(secret.len()));
    values
        .into_iter()
        .fold(text, |text, secret| text.replace(secret, MASKED))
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
        outbound = outbound.header(name, value);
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
