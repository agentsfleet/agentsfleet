//! The services a tenant handler is served through.

use af_core::id::Uuid7;
use af_observability::Analytics;
use afd_auth::scope_grant::MCP_GRANT_SCOPES;
use afd_connector::Dashboard;
use afd_http::auth::Challenge;
use afd_http::route::{MCP_DISCOVERY_PATH, MCP_PATH};
use afd_http::services::{
    FleetSchedules, FleetSteering, Shared, WebhookIngress, WorkspaceApprovals, WorkspaceConnectors,
    WorkspaceFleets, WorkspaceTurns,
};
use afd_sse::Live;

use super::{
    FleetAccess, FleetMemories, FleetRepositories, GithubDirectory, InviteMail, ModelCatalogue,
    TenantBilling, TenantKeys, TenantModelEntries, TenantProviders, TenantTeam, TenantWorkspaces,
    WorkspaceOnboarding, WorkspaceSecrets,
};

/// Public OAuth 2.0 parameters served by `GET /v1/auth/cli-config`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOAuthConfig {
    /// `OpenID` Connect issuer base URL (`[identity] issuer`).
    pub issuer: Box<str>,
    /// Public OAuth 2.0 client identifier (`[identity] client_id`).
    pub client_id: Box<str>,
    /// Web application origin (`[server] app_url`).
    pub app_url: Box<str>,
}

/// The MCP server AI apps connect to (`[mcp] resource_url`), read once at boot.
///
/// A value of this type names a usable address, so no route checks it again.
#[derive(Debug, Clone)]
pub struct McpConfig {
    resource: Box<str>,
    host: Box<str>,
    issuer: Box<str>,
    challenge: Challenge,
}

impl McpConfig {
    /// `None` unless `resource` is exactly `https://<host>/mcp`. A token names
    /// it as its audience byte for byte, so any second spelling would admit no
    /// token at all.
    #[must_use]
    pub fn parse(resource: &str, issuer: &str) -> Option<Self> {
        let url = url::Url::parse(resource).ok()?;
        let host = url.authority();
        // Written back from its parts, so a query, another path or a second
        // spelling fails the comparison.
        let exact = url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && resource == format!("https://{host}{MCP_PATH}");
        if !exact {
            return None;
        }
        let discovery = format!("https://{host}{MCP_DISCOVERY_PATH}");
        Some(Self {
            resource: resource.into(),
            host: host.into(),
            issuer: issuer.into(),
            challenge: Challenge::new(&discovery, &MCP_GRANT_SCOPES).ok()?,
        })
    }

    /// The address an app is given, and the audience its token must name.
    #[must_use]
    pub const fn resource(&self) -> &str {
        &self.resource
    }

    /// The host, with its port when it names one, that calls arrive under.
    #[must_use]
    pub const fn host(&self) -> &str {
        &self.host
    }

    /// The identity provider an app sends the person to (`[identity] issuer`).
    #[must_use]
    pub const fn issuer(&self) -> &str {
        &self.issuer
    }

    /// What a refused app is told, so that it can start sign-in.
    #[must_use]
    pub const fn challenge(&self) -> &Challenge {
        &self.challenge
    }
}

/// The tenant plane: a person's account, workspaces, fleets and the
/// connectors and streams over them.
///
/// Each seam whose store holds something a suite cannot build — a bus
/// connection, an outbound client, a process key — is an associated type, so a
/// suite proving the refusal matrix substitutes its own; a store over a pool
/// and an entropy source is concrete only when its seam is inside the type.
pub trait TenantPlane: Shared {
    /// The tenant's workspace directory — its list, and the create. A second
    /// seam over what production holds as one value with
    /// [`Shared::workspaces`]: the ownership stub owns exactly one workspace,
    /// while this one refuses like every other store.
    type WorkspaceDirectory: TenantWorkspaces;
    /// The workspace directory the tenant-plane verbs act through.
    fn workspace_directory(&self) -> &Self::WorkspaceDirectory;

    /// The tenant's own api-keys.
    type ApiKeys: TenantKeys;
    /// The tenant api-key store.
    fn api_keys(&self) -> &Self::ApiKeys;

    /// The people in an account: invites into it and the members who accepted.
    type Team: TenantTeam;
    /// The account's invite and member store.
    fn team(&self) -> &Self::Team;

    /// The tenant's billing reads.
    type Billing: TenantBilling;
    /// The billing read surface.
    fn billing(&self) -> &Self::Billing;

    /// The priced model catalogue's read surface.
    type Catalogue: ModelCatalogue;
    /// The catalogue the `/v1/models` read acts through.
    fn catalogue(&self) -> &Self::Catalogue;

    /// The tenant's own provider selection, read and written. Bound by both
    /// surfaces the store answers: the registry's `active` flag is computed
    /// against the selection, so a handler holding one and not the other could
    /// not render a row.
    type TenantProviders: TenantProviders + TenantModelEntries;
    /// The store `/v1/tenants/me/provider` acts through.
    fn tenant_providers(&self) -> &Self::TenantProviders;

    /// What an invite's email is sent through: the production mailer reads
    /// the relay out of a vault and dials it, and a suite must reach neither.
    type InviteMail: InviteMail;
    /// The invite email sender.
    fn invite_mail(&self) -> &Self::InviteMail;

    /// Public OAuth 2.0 CLI login discovery parameters, or `None` when `[identity] client_id` is unset.
    fn cli_oauth_config(&self) -> Option<&CliOAuthConfig>;

    /// The MCP server this deployment serves, or `None` when `[mcp]
    /// resource_url` is unset and none of its routes are mounted.
    fn mcp(&self) -> Option<&McpConfig>;

    /// The workspace's fleets surface.
    type Fleets: WorkspaceFleets;
    /// The workspace's fleets: list, install, read, edit, purge.
    fn fleets(&self) -> &Self::Fleets;

    /// The workspace secret surface.
    type Secrets: WorkspaceSecrets;
    /// The workspace's secrets: store, list, replace, delete.
    fn secrets(&self) -> &Self::Secrets;

    /// The approval inbox.
    type Approvals: WorkspaceApprovals;
    /// The operator's queue of approval gates.
    fn approvals(&self) -> &Self::Approvals;

    /// Per-fleet access restrictions and atomic restore-through-inbox store.
    type Access: FleetAccess;
    /// A fleet's access restrictions.
    fn access(&self) -> &Self::Access;

    /// Per-fleet checkout repository configuration store.
    type Repositories: FleetRepositories;
    /// A fleet's configured checkout repositories.
    fn repositories(&self) -> &Self::Repositories;

    /// The fleet memory routes' store: the same `Memories` the runner plane's
    /// capture writes with.
    type Memories: FleetMemories;
    /// A fleet's durable memory: the page, and the forget.
    fn memories(&self) -> &Self::Memories;

    /// What the schedules surface acts through: the concrete plane holds a bus
    /// connection and an outbound HTTP client.
    type Schedules: FleetSchedules;
    /// What a schedule is read, written and fired through.
    fn schedules(&self) -> &Self::Schedules;

    /// The signed-ingress store, asked here for the deployment's platform
    /// secrets a connect signs its state with.
    type Ingress: WebhookIngress;
    /// What a signed delivery is resolved, verified and appended through.
    fn ingress(&self) -> &Self::Ingress;

    /// What the connector routes act through.
    type Connectors: WorkspaceConnectors;
    /// What a connect is started, finished, read and forgotten through.
    fn connectors(&self) -> &Self::Connectors;

    /// Organization-scoped GitHub App repository and branch discovery.
    type Github: GithubDirectory;
    /// Authorized GitHub repository and branch directory for the organization.
    fn github(&self) -> &Self::Github;

    /// What the steer verb acts through.
    type Steering: FleetSteering;
    /// A fleet's message ingress.
    fn steering(&self) -> &Self::Steering;

    /// What the event-history routes act through.
    type Events: WorkspaceTurns;
    /// The narrative log a workspace and its fleets wrote.
    fn events(&self) -> &Self::Events;

    /// What the onboarding surface acts through.
    type Onboarding: WorkspaceOnboarding;
    /// The workspace's onboarding checklist.
    fn onboarding(&self) -> &Self::Onboarding;

    /// The process-wide publisher retained even when live subscriptions are
    /// unavailable: a fleet Archive's runner commands go through it.
    fn runner_commands(&self) -> &afd_bus::Handle;

    /// Authoritative task lifecycle over the same fleet run and turn stores.
    fn tasks(&self) -> &dyn afd_fleet::durable_task::DurableTaskLifecycle;

    /// Read-only subagent lane listing scoped to a workspace and fleet.
    fn subagents(&self) -> &afd_fleet::subagent::SubagentReads;

    /// Fleet-scoped file upload store sharing `[checkpoint.storage]`.
    fn uploads(&self) -> &afd_fleet::upload::Uploads;

    /// A fleet's create from its first message, its read, change and delete,
    /// its trigger rows and the workspace's model choices.
    fn creations(&self) -> &afd_fleet_lifecycle::Creations;

    /// The workspace whose vault holds this deployment's own platform secrets,
    /// or `None` for a deployment that configured none: every surface that
    /// needs one fails closed rather than guessing.
    fn platform_admin_workspace(&self) -> Option<&Uuid7>;

    /// The configured `[checkpoint.storage] credential_name` (`storage-<slug>`),
    /// or [`afd_vault::platform::DEFAULT_STORAGE_CREDENTIAL`] when checkpoint
    /// storage is not configured.
    fn storage_credential_name(&self) -> &str {
        afd_vault::platform::DEFAULT_STORAGE_CREDENTIAL
    }

    /// Where a PERSON goes, as distinct from where this daemon answers: every
    /// connector redirect and an invite's accept link are built from it,
    /// parsed at boot so no request re-parses it.
    fn dashboard(&self) -> &Dashboard;

    /// Where this instance's product events go; it carries its own absence.
    fn analytics(&self) -> &Analytics;

    /// What both live-stream routes act through; `afd_sse::Live::detached`
    /// lets a suite build one with no broker behind it.
    fn live(&self) -> &Live;

    /// This deployment's own base URL, as a minted credential records it: a
    /// credential and the deployment that minted it are one fact, so a
    /// client-asserted `Host` header would let the two disagree.
    fn deployment(&self) -> &str;
}
