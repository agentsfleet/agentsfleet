// All fleet-scoped paths are workspace-scoped. Identity (workspace_id,
// fleet_id, restriction_id, repository_id) goes in the URL path; query params
// are reserved for pagination (starting_after, limit) and search.

export const WORKSPACES_PATH = "/v1/workspaces/";

// Mirrors the daemon's keyset paging parameter, declared in
// rustd/crates/daemon/afd_http/src/openapi/query.rs — the request parameter every
// cursor-paged list accepts.
export const QUERY_STARTING_AFTER = "starting_after";
// The catalogue page's two query parameters. `limit` is bounded 1..100
// server-side; `provider` filters the page.
export const QUERY_LIMIT = "limit";
export const QUERY_PROVIDER = "provider";

// Flat (non-workspace-scoped) routes the CLI hits directly. Centralised
// so the audit catches drift if a server-side rename ships without a
// CLI mirror.
export const HEALTHZ_PATH = "/healthz";
export const AUTH_CLI_CONFIG_PATH = "/v1/auth/cli-config";
export const WORKSPACES_COLLECTION_PATH = "/v1/workspaces";
export const TENANT_API_KEYS_PATH = "/v1/api-keys";
export const TENANT_BILLING_PATH = "/v1/tenants/me/billing";
export const TENANT_PROVIDER_PATH = "/v1/tenants/me/provider";
// The priced model catalogue (model.platform_models and model.platform_model_prices). Shared verbatim with
// the route declared in rustd/crates/daemon/afd_http/src/route/tenant.rs and the dashboard's
// lib/api/model_library.ts. Backs `agentsfleet models list` and the `--provider`
// check — the CLI carries no provider list of its own.
export const MODEL_LIBRARY_PATH = "/v1/models";
export const TENANT_WORKSPACES_PATH = "/v1/tenants/me/workspaces";
// The caller's own account's members and the invites it has sent.
export const TENANT_MEMBERS_PATH = "/v1/tenants/me/members";
export const TENANT_INVITES_PATH = "/v1/tenants/me/invites";
// Who this credential belongs to. Mirrors `TenantRoute::CurrentUser` in
// rustd/crates/daemon/afd_http/src/route/tenant.rs, and the one route on the tenant
// plane that requires no capability — which is why `login` and `whoami`
// both probe it rather than the billing snapshot they used to reach for.
export const USERS_ME_PATH = "/v1/users/me";

// Healthz body envelope — the server's `{status: "ok"}` response.
export const HEALTHZ_STATUS_OK = "ok";

// The precondition every fleet and schedule PATCH or DELETE carries: the tag
// the read before it answered. The daemon refuses a write without one (428).
export const HEADER_IF_MATCH = "If-Match";

const enc = (s: string): string => encodeURIComponent(s);

// Workspace-scoped fleet collection. A POST here is the fleet's first message:
// the daemon writes the fleet and its first turn together.
export const wsFleetsPath = (wsId: string): string =>
  `${WORKSPACES_PATH}${enc(wsId)}/fleets`;

// Workspace-scoped single fleet.
export const wsFleetPath = (wsId: string, fleetId: string): string =>
  `${WORKSPACES_PATH}${enc(wsId)}/fleets/${enc(fleetId)}`;

// Workspace-scoped per-fleet chat messages (POST → 202 with turn_id).
export const wsFleetMessagesPath = (wsId: string, fleetId: string): string =>
  `${WORKSPACES_PATH}${enc(wsId)}/fleets/${enc(fleetId)}/messages`;

// Workspace-scoped per-fleet turn history.
export const wsFleetTurnsPath = (wsId: string, fleetId: string): string =>
  `${WORKSPACES_PATH}${enc(wsId)}/fleets/${enc(fleetId)}/turns`;

export const wsFleetTurnPath = (wsId: string, fleetId: string, turnId: string): string =>
  `${wsFleetTurnsPath(wsId, fleetId)}/${enc(turnId)}`;

// Workspace-scoped per-fleet SSE live tail.
export const wsFleetTurnsStreamPath = (
  wsId: string,
  fleetId: string,
): string =>
  `${WORKSPACES_PATH}${enc(wsId)}/fleets/${enc(fleetId)}/turns/stream`;

// Workspace-scoped per-fleet cross-turn async subagents list.
export const wsFleetSubagentsPath = (wsId: string, fleetId: string): string =>
  `${WORKSPACES_PATH}${enc(wsId)}/fleets/${enc(fleetId)}/subagents`;

// Workspace-scoped per-fleet durable-memory entries (read-only).
export const wsFleetMemoriesPath = (wsId: string, fleetId: string): string =>
  `${WORKSPACES_PATH}${enc(wsId)}/fleets/${enc(fleetId)}/memories`;

export const wsFleetSchedulesPath = (wsId: string, fleetId: string): string =>
  `${WORKSPACES_PATH}${enc(wsId)}/fleets/${enc(fleetId)}/schedules`;

export const wsFleetSchedulePath = (
  wsId: string,
  fleetId: string,
  scheduleId: string,
): string => `${wsFleetSchedulesPath(wsId, fleetId)}/${enc(scheduleId)}`;

// Workspace-scoped per-fleet triggers: what lets a webhook, a GitHub App event
// or a Slack mention wake the fleet. A run adds one; a person lists and removes.
export const wsFleetTriggersPath = (wsId: string, fleetId: string): string =>
  `${wsFleetPath(wsId, fleetId)}/triggers`;

export const wsFleetTriggerPath = (
  wsId: string,
  fleetId: string,
  triggerId: string,
): string => `${wsFleetTriggersPath(wsId, fleetId)}/${enc(triggerId)}`;

// Workspace-scoped secrets vault (workspace-level, not per-fleet).
export const wsSecretsPath = (wsId: string): string =>
  `${WORKSPACES_PATH}${enc(wsId)}/secrets`;

export const wsSecretPath = (wsId: string, name: string): string =>
  `${WORKSPACES_PATH}${enc(wsId)}/secrets/${enc(name)}`;

export const tenantApiKeyPath = (keyId: string): string =>
  `${TENANT_API_KEYS_PATH}/${enc(keyId)}`;

export const tenantMemberPath = (userId: string): string =>
  `${TENANT_MEMBERS_PATH}/${enc(userId)}`;

// Accepting acts for the signed-in person, so it sits under `users/me`.
export const inviteAcceptPath = (inviteId: string): string =>
  `${USERS_ME_PATH}/invites/${enc(inviteId)}/accept`;

const withWorkspaceQuery = (path: string, wsId?: string): string =>
  wsId ? `${path}?workspace_id=${enc(wsId)}` : path;

// Organization-scoped Apps & tools connectors (`/v1/tenants/me/connectors*`).
export const tenantConnectorsPath = (wsId?: string): string =>
  withWorkspaceQuery("/v1/tenants/me/connectors", wsId);

export const tenantConnectorPath = (provider: string, wsId?: string): string =>
  withWorkspaceQuery(`/v1/tenants/me/connectors/${enc(provider)}`, wsId);

// Organization-scoped remote HTTPS MCP servers (`/v1/tenants/me/mcp-servers*`).
export const tenantMcpServersPath = (wsId?: string): string =>
  withWorkspaceQuery("/v1/tenants/me/mcp-servers", wsId);

export const tenantMcpServerPath = (serverId: string, wsId?: string): string =>
  withWorkspaceQuery(`/v1/tenants/me/mcp-servers/${enc(serverId)}`, wsId);

export const tenantMcpServerProbePath = (serverId: string, wsId?: string): string =>
  withWorkspaceQuery(`/v1/tenants/me/mcp-servers/${enc(serverId)}/probe`, wsId);

// Workspace-scoped approval gates. The decision rides its own path segment
// rather than a colon suffix on the identifier: the daemon's router binds one
// parameter per segment, and reading a gate and deciding one carry different
// capabilities (`WorkspaceRoute::ApprovalRead` / `ApprovalResolve`).
export const wsApprovalsPath = (wsId: string): string =>
  `${WORKSPACES_PATH}${enc(wsId)}/approvals`;

export const wsApprovalPath = (wsId: string, gateId: string): string =>
  `${wsApprovalsPath(wsId)}/${enc(gateId)}`;

export const wsApprovalDecisionPath = (
  wsId: string,
  gateId: string,
  decision: string,
): string => `${wsApprovalPath(wsId, gateId)}/${enc(decision)}`;

// Workspace-scoped per-fleet effective access, opt-out restrictions, and checkout repositories.
export const wsFleetAccessPath = (wsId: string, fleetId: string): string =>
  `${WORKSPACES_PATH}${enc(wsId)}/fleets/${enc(fleetId)}/access`;

export const wsFleetAccessRestrictionsPath = (wsId: string, fleetId: string): string =>
  `${WORKSPACES_PATH}${enc(wsId)}/fleets/${enc(fleetId)}/access-restrictions`;

export const wsFleetAccessRestrictionPath = (
  wsId: string,
  fleetId: string,
  restrictionId: string,
): string =>
  `${wsFleetAccessRestrictionsPath(wsId, fleetId)}/${enc(restrictionId)}`;

export const wsFleetRepositoriesPath = (wsId: string, fleetId: string): string =>
  `${WORKSPACES_PATH}${enc(wsId)}/fleets/${enc(fleetId)}/repositories`;

export const wsFleetRepositoryPath = (
  wsId: string,
  fleetId: string,
  repositoryId: string,
): string =>
  `${wsFleetRepositoriesPath(wsId, fleetId)}/${enc(repositoryId)}`;
