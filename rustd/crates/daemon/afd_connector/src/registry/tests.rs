use super::{Archetype, Provider};

/// No two providers share a state domain or a stored nonce provider id.
///
/// Worth a double loop: a shared pair lets one connector's signed state
/// verify AND consume under another's callback, which is a cross-connector
/// grant with nothing in the types to notice.
#[test]
fn no_two_providers_share_a_state_domain_or_nonce_namespace() {
    for (index, one) in Provider::ALL.iter().copied().enumerate() {
        for other in Provider::ALL.iter().copied().skip(index + 1) {
            let (a, b) = (one.state_binding(), other.state_binding());
            assert_ne!(
                a.domain_prefix, b.domain_prefix,
                "`{one}` and `{other}` sign in one domain",
            );
            assert_ne!(
                one.id(),
                other.id(),
                "`{one}` and `{other}` consume one nonce namespace",
            );
        }
    }
}

/// Every state binding names both halves.
///
/// An empty domain prefix is a degenerate binding rather than a typo: it
/// removes the separation the HMAC gets from being domain-scoped, and an
/// empty provider id puts every provider's nonces in one namespace.
#[test]
fn every_state_binding_names_both_of_its_halves() {
    for provider in Provider::ALL.iter().copied() {
        let binding = provider.state_binding();
        assert!(!binding.domain_prefix.is_empty(), "`{provider}` domain");
        assert!(!provider.id().is_empty(), "`{provider}` nonce");
    }
}

/// Every OAuth 2.0 connector asks for something.
///
/// An oauth2 entry with no scopes fails here, because an authorize URL
/// carrying none is a consent screen that grants nothing and a token that
/// opens nothing. The App-install archetype is
/// exempt by construction — a GitHub App carries its own permissions.
#[test]
fn every_oauth_connector_asks_for_at_least_one_scope() {
    for provider in Provider::ALL.iter().copied() {
        if let Archetype::Oauth2(flow) = provider.archetype() {
            assert!(!flow.scopes.is_empty(), "`{provider}` asks for nothing");
            assert!(flow.authorize_endpoint.starts_with("https://"));
            assert!(flow.token_endpoint.starts_with("https://"));
        }
    }
}

/// Slack's token is long-lived; the other three OAuth connectors refresh.
///
/// Pinned because the flag decides whether the credential broker in
/// `afd_credential` holds a re-mint entry for the provider, and the two must
/// not drift.
#[test]
fn only_slack_among_the_oauth_connectors_holds_a_long_lived_token() {
    for provider in Provider::ALL.iter().copied() {
        let Archetype::Oauth2(flow) = provider.archetype() else {
            continue;
        };
        assert_eq!(
            flow.refresh,
            provider != Provider::Slack,
            "`{provider}` refresh flag",
        );
    }
}

/// Every subscription connector declares HTTPS endpoints for subscribing and validating.
#[test]
fn every_subscription_connector_declares_https_endpoints() {
    for provider in Provider::ALL.iter().copied() {
        if let Archetype::Subscription(flow) = provider.archetype() {
            assert!(
                flow.subscription_base_url.starts_with("https://"),
                "`{provider}` subscribe base"
            );
            assert!(
                flow.validate_url.starts_with("https://"),
                "`{provider}` validate URL"
            );
            assert!(provider.event_ingress().is_none());
        }
    }
}
