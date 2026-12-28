//! The resolved per-execution policy that travels on a run.
//!
//! Set once per execution and invariant for its lifetime: where the run may
//! reach on the network, which tools it may call, the inline secrets, and the
//! context budget. Pure data — nothing here interprets a value.

use std::borrow::Cow;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

mod http_egress;

pub use http_egress::{HttpEgress, PACKAGE_MANAGER_DOMAINS};

/// Provider-name prefix routing a custom OpenAI-compatible endpoint through the
/// compatible-provider path with a configured base URL.
///
/// Never the literal `openai`, which is pinned to its own host and silently
/// drops the base URL.
pub const CUSTOM_PROVIDER_PREFIX: &str = "custom:";

/// Outbound HTTP egress posture (`Public internet`, `Packages`, or neither).
///
/// Restricted mode blocks public HTTPS requests unless `package_manager_domains`
/// admits curated package registries. Sandbox network access also depends on
/// the runner's network policy and registry allowlist.
// Keeps the bare name: `runner::NetworkPolicy` is a different shape with the
// same Rust name and publishes as `RunnerNetworkPolicy`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkPolicy {
    /// HTTP destination scope; omitted fails closed as `restricted`.
    #[serde(default)]
    pub http_egress: HttpEgress,
    /// Admit the curated package registry hosts through HTTP tools.
    #[serde(default)]
    pub package_manager_domains: bool,
}

/// An app this run may request a short-lived credential for. Contains its identifier,
/// never a stored credential or token.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mintable<'a> {
    /// The credential name the egress guard tracks this mintable sign-in under.
    #[serde(borrow)]
    pub name: Cow<'a, str>,
    /// The app the broker mints for. The workspace is server-derived.
    #[serde(borrow)]
    pub app: Cow<'a, str>,
    /// Canonical API destination hosts permitted to receive this minted token.
    /// Empty fails closed so a minted token can never be sent to an arbitrary host.
    #[serde(borrow, default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_hosts: Vec<Cow<'a, str>>,
}

/// Whether a bound repository may be written or only read.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepositoryAccess {
    /// Clone and read only.
    Read,
    /// Clone, read, and push.
    Write,
}

/// The repositories a run is bound to, and how it may use them.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryBinding<'a> {
    /// Repositories the run may reach.
    #[serde(borrow)]
    pub repositories: Vec<Cow<'a, str>>,
    /// Whether the run may write to them.
    pub access: RepositoryAccess,
    /// Optional base branch per bound repository; absent means the remote's default branch.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bases: BTreeMap<Cow<'a, str>, Cow<'a, str>>,
    /// Hosting provider (`github`, `gitlab`, ...) per bound repository.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub providers: BTreeMap<Cow<'a, str>, Cow<'a, str>>,
    /// Optional app-supplied clone origin URL per repository (for
    /// self-hosted / private instances like self-hosted GitLab or `code.storage`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub origins: BTreeMap<Cow<'a, str>, Cow<'a, str>>,
    /// Optional daemon-authored repair branch for write-bound runs.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub repair_branch: Option<Cow<'a, str>>,
}

impl RepositoryBinding<'_> {
    /// Named base branch for `repository`, compared without case; `None` when
    /// no base was named (so checkout uses the remote's default branch).
    #[must_use]
    pub fn base_for(&self, repository: &str) -> Option<&str> {
        self.bases
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(repository))
            .map(|(_, base)| base.as_ref())
    }

    /// Hosting provider (`github`, `gitlab`, ...) for `repository`, compared
    /// without case; defaults to `"github"` when absent.
    #[must_use]
    pub fn provider_for(&self, repository: &str) -> &str {
        self.providers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(repository))
            .map_or("github", |(_, provider)| provider.as_ref())
    }

    /// Optional app-supplied clone origin URL for `repository`, compared
    /// without case.
    #[must_use]
    pub fn origin_for(&self, repository: &str) -> Option<&str> {
        self.origins
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(repository))
            .map(|(_, origin)| origin.as_ref())
    }
}

/// Context-budget knobs. `model` and `context_cap_tokens` are upstream-populated
/// passthrough — the runner does not interpret `model`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContextBudget<'a> {
    /// How often a run checkpoints its memory.
    pub memory_checkpoint_every: u32,
    /// Fill fraction at which a stage chunks rather than growing: 0 to 1 of
    /// the context window.
    #[cfg_attr(feature = "openapi", schema(minimum = 0.0, maximum = 1.0))]
    pub stage_chunk_threshold: f32,
    /// The active model, carried through without interpretation.
    #[serde(borrow)]
    pub model: Cow<'a, str>,
    /// The fleet's operating context cap, or zero when unresolved.
    pub context_cap_tokens: u32,
}

/// An enabled remote HTTPS MCP server offered to this run.
///
/// Carries configuration metadata only — never plaintext credentials. When
/// `auth_kind` is `bearer_secret` or `header_secret`, `secret_name` names the
/// entry in `ExecutionPolicy.secrets_map` that `Egressed::connect` resolves.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerPolicy<'a> {
    /// Workspace-unique lowercase slug (`[a-z0-9-]`), used to namespace `mcp__<slug>__*`.
    #[serde(borrow)]
    pub slug: Cow<'a, str>,
    /// Public `https://` Streamable HTTP MCP endpoint URL.
    #[serde(borrow)]
    pub endpoint_url: Cow<'a, str>,
    /// Authentication mode (`none`, `bearer_secret`, or `header_secret`).
    #[serde(borrow)]
    pub auth_kind: Cow<'a, str>,
    /// Vault secret key name in `secrets_map`, when authenticated.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub secret_name: Option<Cow<'a, str>>,
    /// Custom HTTP header name when `auth_kind` is `header_secret`.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub auth_header: Option<Cow<'a, str>>,
}

/// Everything a single run is permitted to do.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecutionPolicy<'a> {
    /// Where the run may reach on the network.
    pub network_policy: NetworkPolicy,
    /// Tools the run may call.
    #[serde(borrow)]
    pub tools: Vec<Cow<'a, str>>,
    /// Static secrets substituted at the tool boundary. Free-form by design.
    pub secrets_map: Option<serde_json::Value>,
    /// App credentials this run may request when needed.
    #[serde(borrow)]
    pub mintable: Vec<Mintable<'a>>,
    /// Enabled remote HTTPS MCP servers offered lazily via `Tools::hold` and `tool_search`.
    #[serde(borrow, default, skip_serializing_if = "Vec::is_empty")]
    pub mcp_servers: Vec<McpServerPolicy<'a>>,
    /// Inference provider name.
    #[serde(borrow)]
    pub provider: Cow<'a, str>,
    /// Saved model inference settings, required for runtime provider connections.
    #[serde(default)]
    pub inference: Option<crate::inference::ModelInference>,
    /// Effort selected at assignment for the run's conversation requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<crate::reasoning::Effort>,
    /// Present when this turn uses the model default for an unavailable effort.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_fallback: Option<crate::reasoning::EffortFallback>,
    /// Saved physical model context, independent of the fleet's operating cap.
    /// Zero is unresolved and cannot authorize a provider connection.
    #[serde(default)]
    pub model_context_tokens: u32,
    /// Provider credential for this run. Secret — never logged, never echoed.
    #[serde(borrow)]
    pub api_key: Cow<'a, str>,
    /// Inference host to dial.
    #[serde(borrow)]
    pub inference_host: Cow<'a, str>,
    /// Base URL override for a compatible provider.
    #[serde(borrow)]
    pub base_url: Option<Cow<'a, str>>,
    /// Repositories the run is bound to, when it is bound to any.
    #[serde(borrow)]
    pub repository_binding: Option<RepositoryBinding<'a>>,
    /// Context-budget knobs for the run.
    #[serde(borrow)]
    pub context: ContextBudget<'a>,
}
