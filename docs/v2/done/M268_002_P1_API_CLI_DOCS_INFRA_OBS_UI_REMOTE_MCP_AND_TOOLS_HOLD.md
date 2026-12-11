<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M268_002: Connect remote HTTP MCP servers and load tools lazily with Tools::hold

**Prototype:** v2.0.0

**Milestone:** M268

**Workstream:** 002

**Date:** Dec 10, 2026

**Status:** IN_PROGRESS

**Priority:** P1, gives every workspace access to thousands of external tools via Model Context Protocol (`MCP`) without context bloat or per-fleet approval ceremony

**Categories:** API, CLI, DOCS, INFRA, OBS, UI

**Batch:** B2, runs after `M268_001` simplifies `NetworkPolicy`

**Depends on:** `M268_001`, uniform `network_policy.allow` host assembly lands first

**Provenance:** Large Language Model (`LLM`) drafted (Gemini 4 Neon, Dec 10, 2026) from existing `guffbolt::tools::mcp` + `afr_tools::egress` plumbing and `origin/main` at `d24762c10`; User Interface (`UI`) commits (`§4`) delegated to ChatGPT 6.2 Astra

**Canonical architecture:** `docs/architecture/connectors.md`; `docs/architecture/runner_execution.md` §Tool catalog; `rustd/guffbolt/GUIDE.md` §Tools

---

## Overview

**Goal (testable):** `integration_mcp_server_tools_discovered_via_tool_search_and_executed`: registering an enabled remote HTTP `MCP` server in a workspace automatically offers its tools to that workspace's fleets through `guffbolt::Tools::hold` and `tool_search`, routes calls through `afr_tools::egress`, and renders cleanly in the Integrations and fleet chat `UI`.

**Problem:** `agentsfleet` already includes `guffbolt::tools::mcp::Server` (HTTP and standard input/output), `Tools::hold` lazy tool search, `afr_tools::egress` `MCP` host admission, and `afd_fleet::subagent::policy` `mcp__` filtering — yet zero `MCP` servers can be registered or wired into fleet runs. Users wanting Sentry, Notion, Datadog, Composio, or internal tools must manually create static secrets and coach fleets to craft raw HTTP requests.

**Solution summary:** Split cleanly into Backend Commits 1–3 and ChatGPT 6.2 Astra `UI` Commits `UI-1`–`UI-3`:
- **Backend Commit 1 (§1):** Add `connector.mcp_servers` Postgres table, `garde` validation (`HTTPS` origin, non-private host), vault secret reference checks, and live HTTP `MCP` `initialize` + `tools/list` probe in `afd_connector`.
- **Backend Commit 2 (§2):** Expose `/v1/workspaces/{workspace_id}/mcp-servers*` routes, `UZ-MCP-*` error codes, regenerated `public/openapi.json`, and `agentsfleet mcp` Command-Line Interface (`CLI`) commands. **Exact handoff point to Astra.**
- **Backend Commit 3 (§3):** Include enabled workspace `MCP` servers in `ExecutionPolicy.mcp_servers` and `network_policy.allow` (zero per-fleet approval cards), wire `guffbolt::tools::mcp::Server::http` into `afr_tools::backed::Backends::tools` via `Tools::hold` + `tool_search`, and add fixture fleet `mcp-scout`.
- **Astra `UI` Commits `UI-1`–`UI-3` (§4):** Typed client + Server Actions (`UI-1`), Integrations page **MCP servers** section with Add/Probe/Toggle/Delete (`UI-2`), fleet **Can access** display + chat `tool_search`/`mcp__*` rows + Playwright `make dry-app` specs (`UI-3`).

**Design flow:**

```text
Workspace admin adds HTTPS MCP server (/w/{id}/integrations or `agentsfleet mcp add`)
  ──► connector.mcp_servers (secret_name ref in vault, never plaintext)
  ──► POST .../probe ──► caches tool_count + returns tools[] for UI preview
  ──► afd_gate::policy::build ──► ExecutionPolicy.mcp_servers + network_policy.allow[]
  ──► agentsfleet-runner Backends::tools ──► guffbolt::tools::mcp::Server::http (via Egressed)
  ──► Tools::hold registers `mcp__<slug>__<tool>` behind `tool_search`
  ──► model calls tool_search -> loads matching schemas -> invokes `mcp__<slug>__<tool>`
```

## PR Intent & comprehension handshake

- **PR title (eventual):** feat(mcp): remote HTTP MCP servers with Tools::hold lazy search
- **Intent (one sentence):** Workspaces connect any remote HTTP `MCP` server once and every fleet discovers and invokes its tools on demand without flooding initial context or raising per-fleet approval cards.
- **Authoring handshake:** Indy requested (Dec 10, 2026) backend commits in Milestone Set 1 paired with `UI` commits delegated to ChatGPT 6.2 Astra, zero extra per-fleet approval ceremony, and uniform egress tied to `M268_001`.
  ASSUMPTIONS I'M MAKING:
  1. Remote Streamable HTTP / Server-Sent Events (`SSE`) `MCP` servers run on the supervisor through `Egressed::connect`, never inside the Firecracker micro-Virtual Machine (`microVM`), so auth headers never enter the sandbox.
  2. Enabled workspace `MCP` servers are automatically available to every active fleet in that workspace; disabling or deleting the server removes it from the next run.
  3. Authentication supports `none`, `bearer_secret` (references an existing workspace vault secret), and `header_secret` (custom header + vault secret); plaintext tokens never appear in `connector.mcp_servers`, logs, or API responses.
- **Implementer handshake:** recorded in the Pull Request Session Notes at PLAN, before any edit (`SPEC-HANDSHAKE`).

## Implementing agent — read these first

1. `rustd/guffbolt/GUIDE.md` — `tools::mcp::Server` and `Tools::hold` APIs already built in `guffbolt`.
2. `rustd/crates/runner/afr_tools/src/backed/mod.rs` — where `Tools::builder()` builds per-run tools.
3. `rustd/crates/runner/afr_tools/src/egress/mod.rs` — `Egressed::connect` already admits `MCP` connections.
4. `rustd/crates/daemon/afd_http/src/route/connector.rs` — connector route registration pattern to mirror.
5. `ui/packages/app/app/(dashboard)/w/[workspaceId]/integrations/connector-actions.ts` — Server Action and `withToken` pattern for Astra's `UI` commits.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/active/M268_002_P1_API_CLI_DOCS_INFRA_OBS_UI_REMOTE_MCP_AND_TOOLS_HOLD.md` | CREATE | This spec |
| `rustd/Cargo.lock` | EDIT | Add `jiff-sqlx` dependency edge for `afd_connector` |
| `rustd/crates/daemon/afd_db/schema/20261210120000_connector_mcp_servers.sql` | CREATE | `connector.mcp_servers` table, partial covering index, and `api_runtime` grants |
| `rustd/crates/daemon/afd_db/src/migration.rs` | EDIT | Register new `connector.mcp_servers` schema file |
| `rustd/crates/daemon/afd_db/tests/integration_migrate/roles.rs` | EDIT | Register `connector.mcp_servers` under `api_runtime` `READ_WRITE` grants |
| `rustd/crates/foundation/af_core/src/error_code/` | EDIT | Add `mcp.rs` (`UZ-MCP-001`..`005`) and wire into `mod.rs` registry |
| `rustd/crates/foundation/af_core/src/problem/` | EDIT | Add `mcp.rs` problem entries and wire into `mod.rs` families |
| `rustd/crates/daemon/afd_connector/Cargo.toml` | EDIT | Add `jiff-sqlx` for `TIMESTAMPTZ(3)` bindings |
| `rustd/crates/daemon/afd_connector/src/` | EDIT | Add `mcp/` CRUD store + live HTTP probe, MCP error kinds, `Connectors::mcp` |
| `rustd/crates/daemon/afd_connector/tests/` | EDIT | Update `error_surface.rs` counts and add live Postgres `integration_mcp_servers.rs` |
| `rustd/crates/daemon/afd_api_wire/src/` | EDIT | Add `mcp.rs` wire request/response shapes and export from `lib.rs` |
| `rustd/crates/daemon/afd_http/src/` | EDIT | Add workspace `/mcp-servers` routes, OpenAPI path params, and `WorkspaceConnectors` MCP methods |
| `rustd/crates/daemon/afd_api_tenant/src/` | EDIT | Add `handler/mcp/` CRUD + probe routes, mount in `lib.rs` and `openapi.rs` |
| `rustd/crates/daemon/afd_api_ingress/src/lib.rs` | EDIT | Return `None` for tenant-owned `ConnectorRoute::Mcp*` variants |
| `rustd/crates/daemon/afd_api/tests/` | EDIT | Update `route_inventory.rs`, `route_meta_total.rs`, `openapi_contract.rs`, and `harness/services.rs` |
| `rustd/crates/protocol/af_wire/src/` | EDIT | Add `McpServerPolicy<'a>` to `ExecutionPolicy` and redact in `redact.rs` |
| `rustd/crates/daemon/afd_gate/src/policy/` | EDIT | Offer `tool_search` when `mcp_servers` is non-empty; compile enabled MCP servers + hosts into `network_policy.allow` |
| `rustd/crates/daemon/afd_fleet/src/` | EDIT | Pass workspace enabled MCP servers during run assembly and strip for `mcp_tools: false` subagents |
| `rustd/crates/runner/afr_tools/src/` | EDIT | Connect enabled HTTP `MCP` servers via `Egressed` into `Tools::hold` behind `tool_search` |
| `rustd/crates/runner/afr_agent/src/` | EDIT | Activate held MCP tool specs in `Router::specs()` and list connected `MCP` slugs in `## Environment` |
| `public/openapi.json` | EDIT | Regenerate with new `/mcp-servers` endpoints |
| `cli/src/` | EDIT | Add `commands/mcp/` (`list\|add\|enable\|disable\|remove\|probe`), API paths, and command tree registration |
| `cli/test/` | EDIT | Add `mcp.unit.test.ts` CLI handler and `runCli` lifecycle tests |
| `tests/fixtures/fleets/mcp-scout.json` | CREATE | Prime fixture proving `MCP` `tool_search` and execution |
| `tests/fixtures/fleets/README.md` | EDIT | Register `mcp-scout` fixture |
| `rustd/crates/e2e/af_e2e/tests/integration_rust_runner_repairs/ci/tests.rs` | EDIT | Remove unused default-feature import (`088f323c6`) |
| `ui/packages/app/.size-limit.mjs` | EDIT | Astra: tighten measured dashboard route budgets |
| `ui/packages/app/lib/api/` | EDIT | Astra `UI-1`: typed server-side API client (`mcp-servers.ts`) and tests |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/integrations/` | EDIT | Astra `UI-1`/`UI-2`: MCP Server Actions, hosted Notion/Sentry sign-in, MCP server editor/rows/section |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/fleets/[id]/` | EDIT | Astra `UI-3`: `FleetMcpAccess` workspace MCP access composition on fleet detail |
| `ui/packages/app/components/domain/fleet/` | EDIT | Astra `UI-3`: display workspace `MCP` servers under **Can access** (`FleetListSections.tsx`, `FleetLists.test.tsx`) |
| `ui/packages/app/components/domain/activity/tools/` | EDIT | Astra `UI-3`: render `tool_search` and `mcp__<slug>__<tool>` rows (`McpActivity.tsx`) |
| `ui/packages/app/components/layout/ShellControls.tsx` | EDIT | Astra: workspace navigation shell controls |
| `ui/packages/app/components/domain/shared/dialogs/intent-shell-controls.test.tsx` | EDIT | Astra: shell controls test coverage |
| `docs/v2/active/M268_002_UI_PLAN.md` | CREATE | Astra UI plan & Playwright test matrix for simplified MCP connections |
| `docs/human_app.html` | EDIT | Interactive HTML prototype for simplified MCP connections |
| `ui/packages/app/tests/` | EDIT | Astra: unit, component, helper, and Playwright specs for MCP management, hosted connections, and activity |
| `ui/packages/design-system/src/design-system/` | EDIT | Workspace navigation refresh (`NavItem.tsx`, `NavItem.test.tsx`) |
| `docs/architecture/connectors.md` | EDIT | Document workspace `MCP` servers and `Tools::hold` flow |

## Applicable Rules

- **`domains/sql.md`** — `SQL-ONEFACT`, `UUID` (`Uuid7`) primary keys, zero static `CHECK`/`DEFAULT` strings in schema.
- **`domains/auth.md`** — Vault `secret_name` ref only; never store or return plaintext auth tokens.
- **`domains/http.md` & `http-surface.md`** — `garde` validation (`&garde::Valid<T>`), `route_inventory.rs` + `route_meta_total.rs`, regenerated `public/openapi.json`.
- **`languages/rust.md`** — `ERR-RS`, `af_core::error_shell!`, `error_lifts!`.
- **`languages/typescript.md` & `docs/DESIGN_SYSTEM.md`** — Clear Signal typography/tokens, Server Components fetch + `"use client"` leaves, zero `console.log`.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `make lint-all` (`clippy`, `ast-grep`, `tsc`, `eslint`) | yes — Rust, `CLI`, and `UI` files | Split new modules cleanly; keep every file ≤350 lines |
| `make test-unit` and `make test-integration` | yes — new schema, API, and runner tool tests | Add unit and live-Postgres integration tests for every Dimension |
| `make dry-app` (Playwright) | yes — Astra `UI-3` | Cover add, probe, toggle, delete, chat rendering, and `UZ-MCP-*` error states |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes | Keep `afd_connector/src/mcp/` split into `store.rs`, `probe.rs`, `model.rs` |

## Prior-Art / Reference Implementations

- **Reference (Backend):** `rustd/crates/daemon/afd_connector/` + `rustd/crates/daemon/afd_http/src/route/connector.rs` — mirror workspace scoping, vault refs, and error codes.
- **Reference (`CLI`):** `cli/src/commands/secrets.ts` — follow all six `CLI` practices (command/handler/error split, JSON default on non-terminal stdout, handler/in-process/subprocess tests).
- **Reference (`UI`):** `ui/packages/app/app/(dashboard)/w/[workspaceId]/integrations/` — mirror `IntegrationsConnectors.tsx`, `connector-rows.tsx`, and `connector-actions.ts`.

## Sections (implementation slices)

### §1 — Backend Commit 1: `connector.mcp_servers` schema, domain store, and live probe

Create `connector.mcp_servers` (`id` `Uuid7`, `workspace_id`, unique `(workspace_id, slug)`, `display_name`, `endpoint_url`, `auth_kind`, `secret_name`, `auth_header`, `enabled`, `cached_tool_count`, `last_probed_at`, `last_probe_error`, `resource_version`, timestamps). Validate `slug` (`[a-z0-9-]`, 1–32 chars) and `endpoint_url` (`HTTPS` only, non-private host via `af_egress::resolve::reachable`) with `garde`. Implement `McpProbe` using `guffbolt::tools::mcp::Server::http` bounded by `[tools] mcp_call_timeout_seconds` to call `initialize` + `tools/list`, cache `cached_tool_count`, and return tool metadata.

- **Dimension 1.1** — **DONE**: Creating an `MCP` server with `http://` or `127.0.0.1` is refused → Test `should_reject_insecure_or_private_mcp_url` (`afd_connector::mcp::model::tests`): returns 400 `UZ-MCP-003`.
- **Dimension 1.2** — **DONE**: Creating an `MCP` server referencing an absent vault secret is refused → Test `should_reject_missing_mcp_secret` (`integration_mcp_servers.rs`): returns 400 `UZ-MCP-004`.
- **Dimension 1.3** — **DONE**: Duplicate slug in the same workspace is refused → Test `should_reject_duplicate_mcp_slug` (`integration_mcp_servers.rs`): returns 409 `UZ-MCP-002`.
- **Dimension 1.4** — **DONE**: Probing a mock HTTP `MCP` server updates `cached_tool_count` and returns discovered tools → Test `integration_mcp_probe_discovers_tools` (`integration_mcp_servers.rs`) + loopback `http_mcp_probe_runs_initialize_session_and_tools_list`.

### §2 — Backend Commit 2: HTTP routes, OpenAPI regeneration, and `CLI` (Astra handoff boundary)

Mount `GET/POST /v1/workspaces/{workspace_id}/mcp-servers`, `PATCH/DELETE /v1/workspaces/{workspace_id}/mcp-servers/{server_id}` (with `If-Match` `ETag` concurrency), and `POST .../probe`. Update `route_inventory.rs`, `route_meta_total.rs`, and regenerate `public/openapi.json`. Implement `agentsfleet mcp list|add|enable|disable|remove|probe` in `cli/`.

- **Dimension 2.1** — **DONE**: Stale `If-Match` `ETag` on `PATCH` is refused without mutating the row → Test `integration_mcp_patch_rejects_stale_etag` (`integration_mcp_servers.rs`) + `PATCH` handler requiring `If-Match` (428 missing / 412 stale).
- **Dimension 2.2** — **DONE**: `POST .../probe` against an unreachable upstream returns `UZ-MCP-005` and records `last_probe_error` → Test `integration_mcp_probe_upstream_failure` (`integration_mcp_servers.rs`) + `POST .../probe` route returning 502 `UZ-MCP-005`.
- **Dimension 2.3** — **DONE**: `agentsfleet mcp add` and `agentsfleet mcp list --json` work end to end → Test `e2e_cli_mcp_lifecycle` (`cli/test/mcp.unit.test.ts` via `runCli`): adds, probes, lists, disables/enables with `If-Match`, and removes a server.

### §3 — Backend Commit 3: `ExecutionPolicy` wiring, runner `Tools::hold` + `tool_search`, and `mcp-scout` fixture

Compile every `enabled = true` workspace `MCP` server into `ExecutionPolicy.mcp_servers` (including resolved auth secret ref, never plaintext in prompts) and inject its host into `network_policy.allow`. In `afr_tools/src/backed/mod.rs`, connect each server via `guffbolt::tools::mcp::Server::http` through `Egressed`, namespace tools as `mcp__<slug>__<tool_name>`, and register them in `Tools::hold` behind `tool_search`. Degrade gracefully (log `mcp_server_connect_failed` and continue run) if an `MCP` server is unreachable at run boot. Scrub auth secrets from all tool outputs.

- **Dimension 3.1** — **DONE**: Initial model request excludes raw `mcp__*` schemas; calling `tool_search` activates matching schemas on the next step and executes `mcp__<slug>__<tool>` → Test `integration_mcp_server_tools_discovered_via_tool_search_and_executed` (`afr_agent::loop::mcp_tests`): model discovers and calls mock `MCP` tool cleanly with secret scrubbing.
- **Dimension 3.2** — **DONE**: Unreachable `MCP` server does not fail the fleet turn → Test `should_degrade_gracefully_when_mcp_server_down` (`afr_tools::backed::mcp::tests`): run continues with remaining tools and logs `mcp_server_connect_failed`.
- **Dimension 3.3** — **DONE**: Subagent spawned with `mcp_tools: false` receives zero `mcp__*` tools and cannot invoke them → Test `should_strip_mcp_tools_for_unprivileged_subagent` (`afd_fleet::subagent::policy_tests`).
- **Dimension 3.4** — **DONE**: Auth header token echoed by a hostile `MCP` server is scrubbed from tool output and never enters the sandbox → Test `should_scrub_mcp_auth_secret_from_output` (`afr_tools::backed::mcp::tests`).

### §4 — Astra `UI` Commits (`UI-1`, `UI-2`, `UI-3`)

Implemented by ChatGPT 6.2 Astra on top of Backend Commit 2's locked OpenAPI:
- **`UI-1`:** `lib/api/mcp-servers.ts` typed client + `mcp-actions.ts` Server Actions (`withToken`).
- **`UI-2`:** Integrations page **MCP servers** section (`McpServersSection.tsx`): list, empty state, Add/Edit dialog with existing vault-secret picker, enable/disable toggle (`useOptimistic` + `If-Match`), **Test connection** probe with bounded-scroll tool list disclosure, Delete confirmation.
- **`UI-3`:** Fleet **Can access** panel listing workspace `MCP` servers + chat transcript renderers for `tool_search` and `mcp__<slug>__<tool_name>` + Playwright `make dry-app` suite.

- **Dimension 4.1** — User adds, probes, toggles, and deletes an `MCP` server on `/w/{workspaceId}/integrations` with error banners for `UZ-MCP-002..005` → Test `mcp_servers_integrations_flow` (e2e Playwright `make dry-app`).
- **Dimension 4.2** — Fleet chat renders `tool_search` pills and formatted `mcp__<slug>__<tool>` activity rows without leaking raw headers → Test `mcp_chat_activity_rendering` (e2e Playwright `make dry-app`).

## Interfaces

- `GET /v1/workspaces/{workspace_id}/mcp-servers` → `{ "items": [McpServerView] }`
- `POST /v1/workspaces/{workspace_id}/mcp-servers` → `201 Created` (`McpServerView`)
- `PATCH /v1/workspaces/{workspace_id}/mcp-servers/{server_id}` (`If-Match`) → `200 OK` (`McpServerView`)
- `DELETE /v1/workspaces/{workspace_id}/mcp-servers/{server_id}` → `204 No Content`
- `POST /v1/workspaces/{workspace_id}/mcp-servers/{server_id}/probe` → `200 OK` (`{ ok, tool_count, tools: [{ name, description }], latency_ms, error }`)
- `af_wire::policy::McpServerPolicy<'a>`: `{ slug, endpoint_url, auth_header, secret_name }`

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Insecure or private `MCP` URL | security | `http://` or loopback/RFC1918 host | 400 `UZ-MCP-003`; row not written | `should_reject_insecure_or_private_mcp_url` |
| Missing vault secret | failure | `secret_name` does not exist in workspace vault | 400 `UZ-MCP-004` | `should_reject_missing_mcp_secret` |
| Duplicate server slug | failure | Second server with same `slug` in workspace | 409 `UZ-MCP-002` | `should_reject_duplicate_mcp_slug` |
| Stale `ETag` update race | failure | Concurrent edit on same server | 412 Precondition Failed | `integration_mcp_patch_rejects_stale_etag` |
| Upstream `MCP` server down at probe | failure | Timeout or 5xx from remote server | 502 `UZ-MCP-005`; records `last_probe_error` | `integration_mcp_probe_upstream_failure` |
| Upstream `MCP` server down at run boot | capacity | Remote server unreachable during fleet turn | Logs `mcp_server_connect_failed`; run continues without that server | `should_degrade_gracefully_when_mcp_server_down` |
| Auth token echoed in tool response | security | Remote `MCP` server reflects `Authorization` header | `af_secrets::Scrub` replaces token before model sees output | `should_scrub_mcp_auth_secret_from_output` |

## Invariants

1. Plaintext `MCP` auth tokens never persist in `connector.mcp_servers`, logs, or API responses — enforced by storing `secret_name` vault refs only and `af_secrets::Scrub` on responses.
2. Every remote `MCP` connection passes `Egressed::connect` (`HTTPS` + non-private `IP`) — enforced in `afr_tools/src/backed/mod.rs`.

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `mcp_server_added` | product | `POST .../mcp-servers` commits | `workspace_id`, `slug`, `auth_kind` | no URL query strings or secrets | `integration_mcp_probe_discovers_tools` |
| `mcp_server_connect_failed` | operator | Runner fails connecting `MCP` server | `run_id`, `slug`, `error_code` | no credentials or headers | `should_degrade_gracefully_when_mcp_server_down` |
| `agentsfleet.mcp.call_ms` | operator | `mcp__*` tool call settles | `slug`, `duration_ms`, `outcome` | no tool arguments or output | `integration_mcp_server_tools_discovered_via_tool_search_and_executed` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | `MCP` server CRUD, validation, and probe pass (§1–§2) | `make test-integration` | exit 0 | P0 | |
| R2 | `Tools::hold` + `tool_search` discovers and executes `mcp__*` tool (§3) | `make test-integration` | exit 0 | P0 | |
| R3 | `CLI` `agentsfleet mcp` lifecycle passes (§2) | `make test-unit` | exit 0 | P0 | |
| R4 | Astra `UI` add/probe/chat rendering passes Playwright (§4) | `make dry-app` | exit 0 | P0 | |
| S1 | All repository lint, unit, and version checks green | `make lint-all && make test-unit && make check-version` | exit 0 | P0 | |
| S2 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

## Dead Code Sweep

N/A: no files deleted.

## Out of Scope

- Local stdio `MCP` servers running inside tenant sandboxes (remote HTTP `MCP` only in `M268_002`).
- Per-fleet `MCP` approval cards (rejected by owner: workspace connection is the grant).

---

## Product Clarity (authoring record)

1. **Successful user moment** — A user pastes a remote HTTP `MCP` server URL (such as Composio or Sentry) on **Integrations**, clicks **Test connection**, sees discovered tools, and immediately asks any fleet to use them with zero extra approvals.
2. **Preserved user behaviour** — Built-in OAuth/App connectors (`GitHub`, `Slack`, `Jira`, `Linear`, `Zoho`) and workspace secrets continue working unchanged.
3. **Optimal-way check** — Wiring `guffbolt`'s already-built `tools::mcp::Server` + `Tools::hold` behind a thin workspace registry avoids custom per-vendor connector code.
4. **Rebuild-vs-iterate** — Iterate directly on existing `guffbolt` and `afr_tools::egress` seams.
5. **What we build** — `connector.mcp_servers` table + API + `CLI` + runner `Tools::hold` wiring + Astra Integrations/chat `UI`.
6. **What we do NOT build** — Per-fleet `MCP` approval cards, stdio sandbox `MCP` execution, or vendor-specific auth lock-in.
7. **Fit with existing features** — Compounds directly with `M268_001` uniform `network_policy.allow` and `M266_004` subagent `mcp_tools` policy intersection. Must not destabilize initial context token budgets (guarded by `Tools::hold`).
8. **Surface order** — Backend Commits 1–2 (`API` + `CLI` + `openapi.json`) first, then Backend Commit 3 and Astra `UI-1`–`UI-3` in parallel.
9. **Dashboard restraint** — Hide discovered tool lists behind an on-demand disclosure with bounded scrolling so 500-tool servers stay crisp.
10. **Confused-user next step** — If a probe fails (`UZ-MCP-005`), the row displays the exact error reason and a **Retry** button beside the endpoint URL.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** Separate schema/probe (§1), API/`CLI` handoff (§2), runner `Tools::hold` (§3), and Astra `UI` (§4) so backend and `UI` ship in clean atomic commits without stepping on each other.
- **Alternatives considered:** Loading all `MCP` tool schemas eagerly into every model request; rejected because a 200-tool server blows up context windows and token costs.
- **Patch-vs-refactor verdict:** an additive **patch** over existing `guffbolt` and `afd_connector` primitives.

## Discovery (consult log)

- **Consults** — Dec 10, 2026: Owner approved the Astra `UI` handoff prompt and backend/UI commit split; confirmed workspace connection is the grant (no per-fleet approval ceremony).
- **Model reviews** — pending `EGM` review before moving to `active/`.
- **Open blockers** — none.
- **Deferrals and transfers** — Full-blown dev soak testing moved to end of Milestone Set 2 (`M269_002`) per owner ruling (Dec 10, 2026 21:46):
  > Owner (Indy, Dec 10, 2026 21:46): "the soak testing must move to milestone set 2 end. and upon completing all memory and so on push the singe PR, with the M269 still active, when it deploys then we can run the soak" — context: soak rubric lives in `M269_002`.
