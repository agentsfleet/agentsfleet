//! Identity provider knob readers (`OIDC_ISSUER`, `OIDC_AUDIENCE`, `OIDC_CLIENT_ID`,
//! `MCP_RESOURCE_URL`, `CLERK_API_BASE`, `CLERK_SECRET_KEY`, and explicit proxy transport).

use af_core::env::{EnvSource, optional};
use afd_api_tenant::services::McpConfig;
use afd_identity::ProviderSecret;

use super::knobs::{
    IDENTITY_HTTP_PROXY_URL_KNOB, IDENTITY_PROVIDER_KNOB, MCP_RESOURCE_URL_KNOB,
    OIDC_AUDIENCE_KNOB, OIDC_CLIENT_ID_KNOB, OIDC_ISSUER_KNOB, OIDC_JWKS_URL_KNOB,
    PROVIDER_API_BASE_KNOB, PROVIDER_SECRET_KNOB, WHY_API_BASE, WHY_API_BASE_UNSAFE, WHY_AUDIENCE,
    WHY_IDENTITY_PROXY, WHY_ISSUER, WHY_MCP_AUDIENCE, WHY_MCP_RESOURCE_URL, WHY_PROVIDER,
    WHY_SECRET,
};
use super::read::{carries_a_token_safely, classify, required, required_secret};
use super::{ClerkBackendConfig, Fault, IdentityConfig, IdentityProvider};

/// Resolves the identity provider, which every boot must have.
///
/// Returns `None` after pushing a fault for each knob that is unset or
/// unusable. There is no "configured nothing" answer: boot refuses without
/// `OIDC_ISSUER` and `OIDC_AUDIENCE`.
pub(super) fn identity<E: EnvSource + ?Sized>(
    env: &E,
    faults: &mut Vec<Fault>,
) -> Option<IdentityConfig> {
    let provider = identity_provider(env, faults);
    let issuer = required(env, faults, OIDC_ISSUER_KNOB, WHY_ISSUER);
    let audience = required(env, faults, OIDC_AUDIENCE_KNOB, WHY_AUDIENCE);
    let clerk = match provider {
        Some(IdentityProvider::Clerk) => clerk_backend(env, faults),
        Some(IdentityProvider::Rauthy) | None => None,
    };
    let transport = identity_transport(env, faults);

    let (Some(provider), Some(issuer), Some(audience), Some(transport)) =
        (provider, issuer, audience, transport)
    else {
        return None;
    };
    if provider == IdentityProvider::Clerk && clerk.is_none() {
        return None;
    }
    let client_id = optional(env, OIDC_CLIENT_ID_KNOB);
    if client_id.as_deref() == Some(audience.as_str()) {
        faults.push(Fault::Invalid {
            knob: OIDC_CLIENT_ID_KNOB,
            why: "must differ from OIDC_AUDIENCE so CLI OAuth tokens stay isolated from API tokens"
                .to_owned(),
        });
        return None;
    }
    let mcp = mcp(
        env,
        faults,
        &issuer,
        [Some(&*audience), client_id.as_deref()],
    );
    Some(IdentityConfig {
        provider,
        mcp,
        issuer: issuer.into(),
        audience: audience.into(),
        client_id,
        jwks_url: optional(env, OIDC_JWKS_URL_KNOB),
        clerk,
        transport,
    })
}

fn identity_provider<E: EnvSource + ?Sized>(
    env: &E,
    faults: &mut Vec<Fault>,
) -> Option<IdentityProvider> {
    let Some(raw) = optional(env, IDENTITY_PROVIDER_KNOB) else {
        return Some(IdentityProvider::Clerk);
    };
    match raw.trim() {
        "clerk" => Some(IdentityProvider::Clerk),
        "rauthy" => Some(IdentityProvider::Rauthy),
        _ => {
            faults.push(Fault::Invalid {
                knob: IDENTITY_PROVIDER_KNOB,
                why: WHY_PROVIDER.to_owned(),
            });
            None
        }
    }
}

fn clerk_backend<E: EnvSource + ?Sized>(
    env: &E,
    faults: &mut Vec<Fault>,
) -> Option<ClerkBackendConfig> {
    let api_base = required(env, faults, PROVIDER_API_BASE_KNOB, WHY_API_BASE)
        .and_then(|raw| provider_api_base(raw, faults));
    let raw_secret = required_secret(env, faults, PROVIDER_SECRET_KNOB, WHY_SECRET);
    let secret = raw_secret.and_then(|raw| {
        classify(
            faults,
            true,
            PROVIDER_SECRET_KNOB,
            WHY_SECRET,
            ProviderSecret::new(raw.expose()),
        )
    });
    Some(ClerkBackendConfig {
        api_base: api_base?.into(),
        secret: secret?,
    })
}

/// Reads the MCP server's address, refusing one that `taken` already names.
///
/// `taken` is every other audience this daemon accepts. A shared value would
/// make one token good both for an AI app and for the person's own account.
fn mcp<E: EnvSource + ?Sized>(
    env: &E,
    faults: &mut Vec<Fault>,
    issuer: &str,
    taken: [Option<&str>; 2],
) -> Option<McpConfig> {
    let raw = optional(env, MCP_RESOURCE_URL_KNOB)?;
    let read = if taken.contains(&Some(&*raw)) {
        Err(WHY_MCP_AUDIENCE)
    } else {
        McpConfig::parse(&raw, issuer).ok_or(WHY_MCP_RESOURCE_URL)
    };
    match read {
        Ok(config) => Some(config),
        Err(why) => {
            faults.push(Fault::Invalid {
                knob: MCP_RESOURCE_URL_KNOB,
                why: why.to_owned(),
            });
            None
        }
    }
}

/// Reads the explicit identity route once; ordinary proxy variables do not opt in.
pub(super) fn identity_transport<E: EnvSource + ?Sized>(
    env: &E,
    faults: &mut Vec<Fault>,
) -> Option<afd_identity::Transport> {
    let Some(raw) = optional(env, IDENTITY_HTTP_PROXY_URL_KNOB) else {
        return Some(afd_identity::Transport::Direct);
    };
    let proxy = reqwest::Url::parse(&raw)
        .ok()
        .filter(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.host_str().is_some()
                && url.path() == "/"
                && url.query().is_none()
                && url.fragment().is_none()
        })
        .and_then(|url| reqwest::Proxy::all(url).ok());
    if let Some(proxy) = proxy {
        return Some(afd_identity::Transport::TrustedProxy(Box::new(proxy)));
    }
    faults.push(Fault::Invalid {
        knob: IDENTITY_HTTP_PROXY_URL_KNOB,
        why: WHY_IDENTITY_PROXY.to_owned(),
    });
    None
}

/// The provider API base, refused unless the provider secret can travel safely.
fn provider_api_base(raw: String, faults: &mut Vec<Fault>) -> Option<String> {
    if reqwest::Url::parse(&raw).is_ok_and(|url| carries_a_token_safely(&url)) {
        return Some(raw);
    }
    faults.push(Fault::Invalid {
        knob: PROVIDER_API_BASE_KNOB,
        why: WHY_API_BASE_UNSAFE.to_owned(),
    });
    None
}
