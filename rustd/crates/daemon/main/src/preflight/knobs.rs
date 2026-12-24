//! Every knob boot reads, and the sentence each one refuses with.
//!
//! Split from `preflight` because the list grows with the product while the
//! collecting logic beside it does not, and a name plus the reason it exists
//! is the part an operator reading a refusal actually meets.

/// The knob carrying the hex master key every vault read is decrypted with.
pub const ENCRYPTION_MASTER_KEY_KNOB: &str = "ENCRYPTION_MASTER_KEY";

/// Which identity provider backs this deployment (`"clerk"` or `"rauthy"`).
pub const IDENTITY_PROVIDER_KNOB: &str = "IDENTITY_PROVIDER";

/// The identity provider's issuer, and the base the key-set URL is derived from.
pub const OIDC_ISSUER_KNOB: &str = "OIDC_ISSUER";

/// The audience this daemon accepts, checked strictly.
pub const OIDC_AUDIENCE_KNOB: &str = "OIDC_AUDIENCE";

/// Public OAuth 2.0 `client_id` for CLI login OIDC `id_token` verification
/// (`[identity] client_id`).
pub const OIDC_CLIENT_ID_KNOB: &str = "OIDC_CLIENT_ID";

/// An explicit key-set endpoint, overriding the one derived from the issuer.
pub const OIDC_JWKS_URL_KNOB: &str = "OIDC_JWKS_URL";

/// The MCP server's public address (`[mcp] resource_url`).
///
/// Optional, and its absence serves no MCP route at all. A token issued for the
/// server names this address as its audience, compared exactly.
pub const MCP_RESOURCE_URL_KNOB: &str = "MCP_RESOURCE_URL";

/// Why an MCP address that is set is still refused.
pub(super) const WHY_MCP_RESOURCE_URL: &str = "an https URL whose path is exactly /mcp, with a \
     lowercase host and no credentials, query or fragment; AI apps are given it, and every token \
     issued for this server names it";

/// Why the MCP address may not double as another audience.
pub(super) const WHY_MCP_AUDIENCE: &str = "must differ from OIDC_AUDIENCE and OIDC_CLIENT_ID so a \
     token granted to an AI app stays isolated from API and CLI tokens";

/// The provider's API base, read for a subject's capability claim.
pub const PROVIDER_API_BASE_KNOB: &str = "CLERK_API_BASE";

/// The secret that authorises this daemon to read a subject's claim.
pub const PROVIDER_SECRET_KNOB: &str = "CLERK_SECRET_KEY";

/// An optional, explicitly trusted proxy for identity-provider HTTP requests.
pub const IDENTITY_HTTP_PROXY_URL_KNOB: &str = "IDENTITY_HTTP_PROXY_URL";

/// Invalid proxy values refuse boot without echoing their possible credentials.
pub(super) const WHY_IDENTITY_PROXY: &str =
    "an absolute http or https proxy URL without a path, query, or fragment";

/// The workspace holding this deployment's own platform credentials.
///
/// The GitHub App and OAuth clients the credential broker mints through live
/// as ordinary vault rows in ONE workspace, so this knob names which. Optional:
/// a deployment that has connected no third party mints nothing.
pub const PLATFORM_ADMIN_WORKSPACE_KNOB: &str = "PLATFORM_ADMIN_WORKSPACE_ID";

/// Which Slack API the answer and interim posts go to.
///
/// Optional, and its absence resolves to `afd_connector::slack::SLACK_API_BASE`.
/// A Slack that is not `slack.com` — a government tenancy, a regional
/// deployment, a local stand-in — is a different base, and the outbound worker
/// and the interim message poster must post to the same one.
pub const SLACK_API_URL_KNOB: &str = "SLACK_API_URL";

/// Why a Slack base that could leak a bot token, or lose the method path, refuses boot.
///
/// Every workspace's bot token rides to this base as a bearer, from the answer
/// worker and the interim poster alike, so plain http is accepted only for a
/// loopback host. The value itself is never echoed.
pub(super) const WHY_SLACK_API_URL: &str = "an https URL, or http only on a loopback host for a \
     local stand-in, with no query or fragment; every workspace's Slack bot token is sent to it";

/// What a signup event from the identity provider is verified against.
///
/// Optional, and its absence is FAIL-CLOSED rather than a degradation: the
/// route refuses every delivery, because accepting an unverified one on a
/// public endpoint that creates accounts would be strictly worse than serving
/// none.
pub const IDENTITY_WEBHOOK_SECRET_KNOB: &str = "CLERK_WEBHOOK_SECRET";

/// Where a person goes to approve a command-line login.
///
/// Optional, with the production dashboard as its default, because every
/// deployment but a developer's own points at the same place, and refusing to
/// boot over a knob with one sensible value would be ceremony.
pub const APP_URL_KNOB: &str = "APP_URL";

/// The dashboard [`APP_URL_KNOB`] falls back to.
pub(super) const APP_URL_DEFAULT: &str = "https://app.agentsfleet.net";

/// Why [`APP_URL_KNOB`] must parse: every link a person follows hangs off it.
pub(super) const WHY_APP_URL: &str = "an absolute http(s) URL with no credentials, query or \
     fragment; every connector redirect and invite link is built under it";

/// This deployment's own base URL, as a minted credential records it.
///
/// Optional with a default, exactly as [`APP_URL_KNOB`] is and for the same
/// reason: every deployment but a developer's own points at the same place, and
/// refusing to boot over a knob with one sensible value would be ceremony.
pub const API_URL_KNOB: &str = "API_URL";

/// The deployment [`API_URL_KNOB`] falls back to.
pub(super) const API_URL_DEFAULT: &str = "https://api.agentsfleet.net";

/// Why [`API_URL_KNOB`] must be a clean HTTP(S) origin.
pub(super) const WHY_API_URL: &str = "an absolute http(s) URL with no query or fragment; \
     webhook callbacks and minted credentials record it as this deployment's origin";

/// Where `PostHog` product events are ingested when the `analytics-posthog` system
/// vault bag holds an `api_key`.
///
/// `POSTHOG_HOST`. Unset leaves the `posthog` client on its own default
/// ingestion host. A knob rather than a constant because a self-hosted `PostHog`
/// and the EU region are both real, and neither is a code change.
pub(super) const POSTHOG_HOST_KNOB: &str = "POSTHOG_HOST";

/// How many concurrent event streams one instance carries.
///
/// `SSE_MAX_STREAMS`, and it is a knob rather than a constant because it is the
/// one ceiling an operator tunes against their own host: a stream costs a task
/// and a pub/sub map entry, so the right number is a property of the box.
pub(super) const SSE_MAX_STREAMS_KNOB: &str = "SSE_MAX_STREAMS";

/// Why a stream ceiling that will not parse refuses boot.
pub(super) const WHY_SSE_MAX_STREAMS: &str =
    "a whole number of concurrent event streams, at least 1";

/// Why a set platform-admin workspace has to be an identifier.
pub(super) const WHY_PLATFORM_ADMIN: &str = "the workspace holding this deployment's platform credentials, as a UUIDv7; unset it to serve without on-demand credential minting or platform vault bags";

/// Why the daemon needs the API database role.
pub(super) const WHY_DATABASE: &str = "the API role's Postgres connection URL";

/// Why the daemon needs the event bus.
pub(super) const WHY_NATS: &str =
    "comma-separated NATS seed URLs with the credentials in the userinfo";

/// Why the daemon needs the master key.
pub(super) const WHY_KEK: &str = "64 hex characters; every stored credential is sealed under it";

/// Why an identity provider needs an issuer once any of its knobs is set.
pub(super) const WHY_ISSUER: &str =
    "the identity provider's issuer URL; the key-set endpoint is derived from it";

/// Why it needs an audience.
pub(super) const WHY_AUDIENCE: &str = "the audience this daemon accepts, checked strictly so a token minted for a sibling service is refused";

/// Why it needs an API base.
pub(super) const WHY_API_BASE: &str =
    "the provider API base a subject's capability claim is read from";

/// Why a provider API base that is set is still refused.
pub(super) const WHY_API_BASE_UNSAFE: &str = "an https URL, or http only on a loopback host for a \
     local stand-in; the provider secret key is sent to it on every capability read";

/// Why an unrecognised identity provider refuses boot.
pub(super) const WHY_PROVIDER: &str = "either \"clerk\" (default) or \"rauthy\"";

/// Why it needs a secret.
pub(super) const WHY_SECRET: &str = "the provider secret that authorises reading a subject's claim";
