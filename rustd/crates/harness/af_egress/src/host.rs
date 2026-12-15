//! Canonical host parsing shared by static secret host binding and the
//! supervisor's registry/package firewall rules.
//!
//! Entries may carry a scheme, port, path, or trailing DNS root dot; reading
//! each as a URL under `https://` when no scheme is present extracts one
//! canonical lowercase hostname across daemon and runner checks.

use url::{Host, Url};

/// What an entry naming its scheme carries; one without is read as a host.
const SCHEME_SEPARATOR: &str = "://";
/// The scheme a bare entry is read under, to find its host.
const ASSUMED_SCHEME: &str = "https://";

/// The canonical host `entry` names, or `None` when no host can be read from it.
///
/// A port, scheme, path or userinfo is dropped. A domain is lowercased, as DNS
/// compares it, and an address literal is spelled without brackets, so
/// `https://API.Stripe.com:443/v1` names `api.stripe.com` and `[::1]:80` names
/// `::1`.
#[must_use]
pub fn canonical_host(entry: &str) -> Option<String> {
    let url = if entry.contains(SCHEME_SEPARATOR) {
        Url::parse(entry)
    } else {
        Url::parse(&format!("{ASSUMED_SCHEME}{entry}"))
    };
    canonical_url(url.ok()?)
        .ok()?
        .host()
        .map(|host| spelled(&host))
}

/// Normalize the DNS root label once, before checking which network and
/// credential policies apply. The outgoing request uses the same host.
pub(crate) fn canonical_url(mut url: Url) -> Result<Url, url::ParseError> {
    if let Some(domain) = url.domain().and_then(|host| host.strip_suffix('.')) {
        if domain.is_empty() || domain.ends_with('.') {
            return Err(url::ParseError::InvalidDomainCharacter);
        }
        let host = domain.to_owned();
        url.set_host(Some(&host))?;
    }
    Ok(url)
}

/// Match an already canonical URL host against a configured bare hostname.
pub(crate) fn names_host(configured: &str, canonical: &str) -> bool {
    configured
        .strip_suffix('.')
        .unwrap_or(configured)
        .eq_ignore_ascii_case(canonical)
}

/// `host` as [`canonical_host`] spells an entry's.
fn spelled(host: &Host<&str>) -> String {
    match host {
        Host::Domain(domain) => domain.to_ascii_lowercase(),
        Host::Ipv4(address) => address.to_string(),
        Host::Ipv6(address) => address.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{canonical_host, names_host};

    #[test]
    fn canonical_host_normalizes_bare_hosts_urls_and_literals() {
        let cases = [
            ("API.Stripe.com", Some("api.stripe.com")),
            ("api.stripe.com.", Some("api.stripe.com")),
            ("https://API.Stripe.com:443/v1?x=1", Some("api.stripe.com")),
            ("https://api.github.com./repos", Some("api.github.com")),
            ("127.0.0.1:8080", Some("127.0.0.1")),
            ("[::1]:80", Some("::1")),
        ];
        for (input, expected) in cases {
            assert_eq!(canonical_host(input).as_deref(), expected, "{input}");
        }
        assert!(names_host("API.GitHub.com.", "api.github.com"));
        assert!(!names_host("api.github.com", "evil.example"));
    }

    #[test]
    fn canonical_host_rejects_empty_and_malformed_inputs() {
        for bad in [
            "",
            "https://",
            "https://.",
            "example.com..",
            "https://example.com:badport",
            "https://user:pass@",
        ] {
            assert_eq!(canonical_host(bad), None, "{bad}");
        }
    }
}
