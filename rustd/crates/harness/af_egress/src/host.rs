//! Canonical host parsing shared by static secret host binding and the
//! supervisor's registry/package firewall rules.
//!
//! Entries may carry a scheme, port, path, or trailing DNS root dot; reading
//! each as a URL under `https://` when no scheme is present extracts one
//! canonical lowercase hostname across daemon and runner checks.

use url::Url;

/// The canonical host `entry` names, or `None` when no host can be read from it.
#[must_use]
pub fn canonical_host(entry: &str) -> Option<String> {
    af_secrets::canonical_host(entry)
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
            ("::1", Some("::1")),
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
