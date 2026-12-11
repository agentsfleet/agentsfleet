<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M268_003: Connected workspace integrations grant access directly, fleets report to output destinations, and events start durable tasks

**Prototype:** v2.0.0

**Milestone:** M268

**Workstream:** 003

**Date:** Dec 10, 2026

**Status:** IN_PROGRESS

**Priority:** P1, removes approval friction for connected apps, stops proactive runs from dying silently in web chat, and lets event wakes run durable tasks

**Categories:** API, CLI, DOCS, INFRA, OBS, UI

**Batch:** B2, runs after `M268_001`

**Depends on:** `M268_001`, uniform egress host assembly lands first

**Provenance:** Large Language Model (`LLM`) drafted (Gemini 4 Neon, Dec 10, 2026) from Indy's explicit autonomy rulings and `origin/main` at `d24762c10`

**Canonical architecture:** `docs/architecture/user_flow.md`; `docs/architecture/durable_tasks.md` §How a task starts; `docs/architecture/run_flow.md`

---

## Overview

**Goal (testable):** `integration_connected_fleet_wakes_on_event_runs_durable_task_and_delivers_output`: a fleet in a workspace with connected Slack or GitHub receives connected integration credentials automatically without approval cards, sees connected provider names on Turn 1, launches a durable task directly from a webhook, schedule, or GitHub event, and delivers its answer to its configured output destination.

**Problem:** Four friction points force constant human babysitting today: (1) new fleets must call `request_access` for already-connected workspace integrations (`github`, `slack`, `linear`, `jira`, `zoho`), (2) `Prompt::new` hides which connectors and secrets the workspace already has, while `fleet-starters.json` forces multi-turn interviews, (3) cron, webhook, and GitHub turns have no `reply_provider`, so proactive answers sit unseen in the dashboard, and (4) `durable_task/accept/source.rs` refuses `task_start` with `UZ-DT-007` on webhook, schedule, and GitHub turns.

**Solution summary:** Automatically attach all connected, non-revoked workspace integrations (`github`, `slack`, `linear`, `jira`, `zoho`) AND all non-revoked workspace static vault secrets to every fleet's `ExecutionPolicy` so adding a secret or connecting an integration to a workspace IS the grant (killing `request_access` approval cards for both; only `ask_user` pauses for human input unless a fleet has an explicit `revoked` row) (§1). Inject read-only workspace capability names (never values) into `Prompt::new`, add optional workspace default `http_egress`, and refresh `fleet-starters.json` (§2). Add fleet output destination columns (`output_provider`, `output_address`, `output_mode`) + `output_set` tool + dashboard **Reports to** display so proactive turns and `durable_task_report` enqueue into `thread.deliveries` (§3). Lift `UZ-DT-007` in `is_task_source()` directly for `Webhook`, `Cron`, and `GitHubApp` turns with zero extra permission flags or per-fleet budgets (§4).

**Design flow:**

```text
Turn 1: fleet sees {connected_integrations, mcp_servers, secret_names} (names only)
  ──► uses connected GitHub/Slack/Linear immediately (zero approval card)
  ──► configures trigger + output_set (e.g., Slack #ops, mode = quiet_ok)

Later (2 AM webhook / cron / GitHub event):
  ──► thread.turns (producer = webhook | cron | github_app)
  ──► task_start admitted directly (no UZ-DT-007, no allows_durable_task flag)
  ──► durable task finishes ──► durable_task_report ──► thread.deliveries ──► Slack #ops
```

## PR Intent & comprehension handshake

- **PR title (eventual):** feat(fleet): auto-grant connected apps, output routes, event tasks
- **Intent (one sentence):** Fleets use connected workspace integrations without approval ceremony, launch durable tasks from automated events, and deliver proactive reports to a configured channel.
- **Authoring handshake:** Indy explicitly ruled (Dec 10, 2026): "I dont want too many approvals, when i connected slack or github i granted the grant so donot add complexity and crap. I dont want a allow_durable_task crap and budget crap".
  ASSUMPTIONS I'M MAKING:
  1. Adding a static vault secret or connecting an OAuth/App integration (`github`, `slack`, `linear`, `jira`, `zoho`) to a workspace IS the grant for all active fleets in that workspace — zero `request_access` approval cards pause a turn (per Indy's explicit ruling: "Yes - #3 kill secret approval cards yes"). Only `ask_user` pauses for human input.
  2. An explicit per-fleet revoke (`DELETE .../integration-grants/{id}`) still blocks that specific fleet from receiving the revoked integration or secret without affecting sibling fleets.
  3. Existing `billing.wallets` remains the sole spend control — zero per-fleet budget columns or tables are added.
- **Implementer handshake:** recorded in the Pull Request Session Notes at PLAN, before any edit (`SPEC-HANDSHAKE`).

## Implementing agent — read these first

1. `rustd/crates/daemon/afd_gate/src/policy/build/mod.rs` — where approved grants compile into `ExecutionPolicy.mintable` and `repository_binding`.
2. `rustd/crates/runner/afr_agent/src/prompt/mod.rs` — `Prompt::new` and `## Environment` block.
3. `rustd/crates/daemon/afd_fleet/src/durable_task/accept/source.rs` — `is_task_source()` currently refusing webhooks/cron (`UZ-DT-007`).
4. `rustd/crates/daemon/afd_db/schema/20261108121900_fleet_fleets.sql` — `fleet.fleets` schema to extend with output columns.
5. `tests/fixtures/fleets/watch-dog.json` and `tests/fixtures/fleets/night-owl.json` — prime fixtures updated here.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/active/M268_003_P1_API_CLI_DOCS_INFRA_OBS_UI_ZERO_CEREMONY_AUTONOMOUS_FLEETS.md` | CREATE | This spec |
| `rustd/crates/daemon/afd_db/schema/20261108121900_fleet_fleets.sql` | EDIT | Add `output_provider`, `output_address`, `output_mode` columns in place (pre-launch rule) |
| `rustd/crates/daemon/afd_db/schema/20261108120300_identity_workspaces.sql` | EDIT | Add `default_http_egress` column for new fleets |
| `rustd/crates/daemon/afd_tenant/src/` | EDIT | Persist optional `default_http_egress` on workspace creation |
| `rustd/crates/daemon/afd_fleet_lifecycle/src/` | EDIT | Inherit workspace `default_http_egress` on create and support `output_provider`/`output_address`/`output_mode` in read/patch |
| `rustd/crates/daemon/afd_fleet_lifecycle/tests/` | EDIT | Live Postgres proofs for workspace default egress inheritance and fleet output validation |
| `rustd/crates/daemon/afd_api_wire/src/` | EDIT | Add workspace `default_http_egress` and fleet output destination wire fields |
| `rustd/crates/daemon/afd_http/src/` | EDIT | Add `RunnerRoute::Output` for `output_set` verb |
| `rustd/crates/daemon/afd_api_tenant/src/` | EDIT | Wire workspace `default_http_egress` and fleet output destination fields |
| `rustd/crates/daemon/afd_api_runner/src/` | EDIT | Mount `PUT /v1/runners/me/runs/{run_id}/output` fenced handler |
| `rustd/crates/daemon/afd_api/tests/` | EDIT | Update route inventory/meta total and OpenAPI checks |
| `rustd/crates/daemon/afd_gate/src/policy/` | EDIT | Auto-include connected non-revoked workspace integrations + static vault secrets; offer `output_set` |
| `rustd/crates/daemon/afd_turns/src/` | EDIT | Declare `Producer::PROACTIVE_OUTPUT` closed constant for fallback delivery |
| `rustd/crates/protocol/af_wire/src/` | EDIT | Add `workspace_capabilities` names-only struct to `RunPayload` and `output_verb` request/response |
| `rustd/crates/protocol/af_wire/tests/` | EDIT | Snapshot `RUN_OUTPUT` route template |
| `rustd/crates/runner/afr_agent/src/` | EDIT | Render `## Workspace integrations` block (names only, zero secrets) |
| `rustd/crates/runner/afr_agent/tests/golden/offered_tools.json` | EDIT | Add `output_set` golden tool specification |
| `rustd/crates/runner/afr_supervisor/src/` | EDIT | Wire `output_set` control-plane verb client |
| `rustd/crates/daemon/afd_fleet/src/` | EDIT | Auto-grant non-revoked workspace credentials, build `workspace_capabilities`, lift `UZ-DT-007` + PR target dedup, report output destination fallback |
| `rustd/crates/daemon/afd_fleet/tests/` | EDIT | Live Postgres proofs for output fallback, `quiet_ok`, event-triggered durable tasks, and PR target dedup |
| `rustd/crates/runner/afr_tools/src/` | EDIT | Implement `output_set` fenced runner verb tool |
| `public/openapi.json` | EDIT | Regenerate with workspace `default_http_egress` and fleet output destination fields |
| `cli/` | EDIT | Add `agentsfleet fleet output set\|clear`, golden help, command matrix, and unit tests |
| `ui/packages/app/public/fleet-starters.json` | EDIT | Replace interview starters with inspect-and-propose starters |
| `ui/packages/app/lib/api/fleet-detail.ts` | EDIT | Parse optional fleet output destination fields |
| `ui/packages/app/components/domain/fleet/` | EDIT | Render **Reports to** beside **Wakes on** |
| `ui/packages/app/tests/helpers/fleet-lists-fixture.tsx` | EDIT | Support optional output destination fields in fleet lists test fixture |
| `tests/fixtures/fleets/watch-dog.json` | EDIT | Remove `request_access` ceremony; add output destination |
| `tests/fixtures/fleets/night-owl.json` | EDIT | Add output destination and webhook-triggered durable task proof |
| `docs/architecture/user_flow.md` | EDIT | Update auto-grant access and output routing flow |
| `docs/architecture/durable_tasks.md` | EDIT | Update event-triggered durable task rules and PR target dedup |
| `docs/architecture/run_flow.md` | EDIT | Update `watch-dog` zero-ceremony access and proactive output delivery flow |

## Applicable Rules

- **`domains/sql.md`** — Pre-launch in-place table edits; no static `CHECK` or `DEFAULT` strings in schema.
- **`domains/auth.md`** — `workspace_capabilities` carries public names only; zero secret bytes ever reach `RunPayload` or prompts.
- **`domains/http.md`** — `garde` validation on `output_provider`, `output_address`, and `output_mode`.
- **`tests.md`** — `TCF`, `TEST-PARTIAL`, `SPEC-E2E`.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `make lint-all`, `make test-unit`, `make test-integration` | yes | Cover auto-grants, prompt scrubbing, output routing, and event `task_start` |
| `make dry-app` (Playwright) | yes | Verify updated `fleet-starters.json` and **Reports to** panel |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes | Keep `source.rs`, `prompt/mod.rs`, and report delivery fallback modular |

## Prior-Art / Reference Implementations

- **Reference:** `rustd/crates/daemon/afd_outbound/src/delivery/` — reuse the existing `thread.deliveries` lane queue and `SlackPoster` verbatim for fleet output destinations.

## Sections (implementation slices)

### §1 — Connected-is-Granted for Workspace Integrations & Static Vault Secrets

Change grant resolution in `afd_gate/src/policy/approved/` and `afd_fleet/src/run/deliver/` so every connected workspace integration (`github`, `slack`, `linear`, `jira`, `zoho`) and every workspace custom static vault secret (excluding `ProviderKey`, `CustomEndpoint`, and `checkpoint_key`) is automatically available to active fleets in that workspace unless an explicit `revoked` row exists for `(fleet_id, service)`. Also auto-approve `request_access` calls for non-revoked static secrets in `afd_fleet/src/run/access/asked.rs`.

- **Dimension 1.1** — Brand-new fleet in a GitHub-connected workspace receives `github` in `ExecutionPolicy.mintable` without calling `request_access` → Test `integration_connected_github_works_without_approval_card` (unit + integration).
- **Dimension 1.2** — Explicitly revoking `github` or a static secret on one fleet omits it from that fleet's next run while sibling fleets retain it → Test `integration_per_fleet_revoke_overrides_workspace_connection` (unit + integration).
- **Dimension 1.3** — Workspace static vault secret (e.g. `grafana` / `squirrel-stash`) reaches `ExecutionPolicy.secrets_map` directly with zero approval card → Test `integration_static_secret_works_without_approval_card` (unit + integration).

### §2 — Workspace-Aware Onboarding & Default Network Posture

Pass `workspace_capabilities` (`connected_integrations`, `mcp_servers`, `secret_names` — names only) on `RunPayload` and render them under `## Workspace integrations` in `afr_agent/src/prompt/mod.rs`. Add `default_http_egress` (`restricted` | `public`) on `identity.workspaces` inherited when creating a fleet without an explicit override. Refresh `ui/packages/app/public/fleet-starters.json` so fleets inspect connected resources and propose a concrete setup on Turn 1.

- **Dimension 2.1** — System prompt lists connected provider slugs and secret names while containing zero secret values → Test `should_include_workspace_names_and_never_values_in_prompt` (unit).
- **Dimension 2.2** — New fleet inherits workspace `default_http_egress = public` when omitted on create → Test `integration_workspace_default_egress_inherited_on_create` (integration).

### §3 — Fleet Output Destinations (`Reports to`)

Add `output_provider`, `output_address`, and `output_mode` (`always` | `quiet_ok`) to `fleet.fleets`. Allow setting/clearing via `PATCH /v1/workspaces/{w}/fleets/{f}`, the runner tool `output_set`, and `agentsfleet fleet output set|clear`. On turn settlement (including `durable_task_report`), if `reply_provider` is `NULL` and `output_provider` is set, enqueue a `thread.deliveries` row unless `output_mode == "quiet_ok"` and the turn emitted the `NO_ACTION` quiet marker. Render **Reports to** in `FleetListSections.tsx`.

- **Dimension 3.1** — Scheduled cron turn with no `reply_provider` delivers its answer to the fleet's Slack `output_address` → Test `integration_cron_turn_delivers_to_fleet_output_destination` (integration).
- **Dimension 3.2** — `quiet_ok` skips outbound delivery when the fleet marks no noteworthy findings while still settling the turn → Test `should_suppress_quiet_ok_outbound_delivery` (integration).
- **Dimension 3.3** — Setting `output_provider = "slack"` when Slack is not connected returns 400 refusal → Test `should_reject_unconnected_output_provider` (integration).

### §4 — Event-Triggered Durable Tasks (Lift `UZ-DT-007`)

Update `is_task_source()` in `afd_fleet/src/durable_task/accept/source.rs` so `Producer::Webhook`, `Producer::Cron`, and `Producer::GitHubApp` turns are admitted directly to `task_start` — zero `allows_durable_task` flag and zero per-fleet budget table. Keep existing `operation_id` replay deduplication and add active-target deduplication so duplicate `PR` webhooks on the same head do not fork duplicate concurrent tasks.

- **Dimension 4.1** — Signed webhook turn calls `task_start`, executes across runs, and settles done without `UZ-DT-007` → Test `integration_webhook_turn_starts_durable_task` (integration).
- **Dimension 4.2** — Cron turn starts a durable task and delivers its `durable_task_report` to the fleet's Slack output destination → Test `integration_connected_fleet_wakes_on_event_runs_durable_task_and_delivers_output` (e2e).
- **Dimension 4.3** — Duplicate GitHub `pull_request` event on the same head reuses or steers the active task rather than creating a second task → Test `integration_duplicate_pr_event_does_not_fork_task` (integration).

## Interfaces

- `PATCH /v1/workspaces/{workspace_id}/fleets/{fleet_id}` adds optional `{ output_provider, output_address, output_mode }`.
- Runner tool `output_set { provider, address, mode? }` calls fenced `PUT /v1/runners/me/runs/{run_id}/output`.
- `af_wire::run::WorkspaceCapabilities`: `{ connected_integrations: Vec<String>, mcp_servers: Vec<McpSummary>, secret_names: Vec<String> }`.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Unconnected output provider | failure | `output_set` or `PATCH` names `slack` before Slack is connected | 400 refusal; fleet row unchanged | `should_reject_unconnected_output_provider` |
| Secret byte leak into prompt metadata | security | Vault value accidentally included in `workspace_capabilities` | Only key names are queried from `afd_vault::Directory`; zero plaintext read | `should_include_workspace_names_and_never_values_in_prompt` |
| Webhook storm spawning duplicate tasks | capacity | Repeated deliveries for same `PR` head | Deduplicated against active task target; no second task row created | `integration_duplicate_pr_event_does_not_fork_task` |
| Revoked integration still used | security | Fleet has explicit `revoked` grant row | Excluded in `afd_gate/src/policy/approved/` | `integration_per_fleet_revoke_overrides_workspace_connection` |

## Invariants

1. `workspace_capabilities` queries metadata directory only and never opens vault ciphertext — enforced by typing `afd_vault::Directory` rather than `Vault`.
2. Outbound fleet reports use the exact same `thread.deliveries` ordered lane and secret-masking path as Slack replies — enforced in `afd_fleet/src/run/report/`.

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `fleet_output_changed` | product | `output_set` or `PATCH` changes output destination | `workspace_id`, `fleet_id`, `provider`, `mode` | no channel text or secrets | `integration_cron_turn_delivers_to_fleet_output_destination` |
| `durable_task_started_by_event` | operator | `task_start` succeeds from `webhook`, `cron`, or `github_app` | `workspace_id`, `fleet_id`, `producer` | no prompt or payload body | `integration_webhook_turn_starts_durable_task` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | Connected integrations auto-grant; static secrets still prompt (§1) | `make test-integration` | exit 0 | P0 | |
| R2 | Prompt includes workspace capability names only (§2) | `make test-unit` | exit 0 | P0 | |
| R3 | Cron and durable task reports deliver to fleet output destination (§3–§4) | `make test-integration` | exit 0 | P0 | |
| R4 | Updated `fleet-starters.json` and **Reports to** render cleanly (§2–§3) | `make dry-app` | exit 0 | P0 | |
| S1 | All lint, unit, and version checks green | `make lint-all && make test-unit && make check-version` | exit 0 | P0 | |
| S2 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

## Dead Code Sweep

N/A: no files deleted.

## Out of Scope

- Per-fleet spend budgets and `allows_durable_task` approval flags (explicitly rejected by Indy).
- Outbound posters beyond Slack (`GitHub`, `Linear`, `Jira`, `Zoho` posters land in `M269_002`).

---

## Product Clarity (authoring record)

1. **Successful user moment** — A user connects GitHub and Slack once, tells a new fleet *"watch my repo's failing Continuous Integration (`CI`) and ping `#ops` with a draft fix"*, and wakes up to a Slack summary linking a tested draft `PR` with zero intermediate approval clicks.
2. **Preserved user behaviour** — Static vault secrets (`careful-squirrel`) still prompt for approval; existing chat, triggers, and schedules work unchanged.
3. **Optimal-way check** — Treating workspace connection as the grant and lifting `UZ-DT-007` directly removes three artificial gates in one pass.
4. **Rebuild-vs-iterate** — Iterate directly on `afd_gate`, `thread.deliveries`, and `durable_task/accept/source.rs`.
5. **What we build** — Auto-grant connected integrations, workspace capability summary in prompts, fleet output destination + `quiet_ok`, and event-triggered durable tasks.
6. **What we do NOT build** — No `allows_durable_task` toggle, no per-fleet budget table, no new approval cards for connected apps.
7. **Fit with existing features** — Pairs with `M268_002` (`MCP` servers show up in `workspace_capabilities` immediately) and `M269_002` (adds `GitHub`/`Linear`/`Jira`/`Zoho` as output providers). Must not destabilize `careful-squirrel` static secret cards.
8. **Surface order** — Backend + `CLI` + small `UI` **Reports to** row together.
9. **Dashboard restraint** — Single **Reports to** line beside **Wakes on**; no complex notification rule builder.
10. **Confused-user next step** — If `output_set` names an unconnected provider, the refusal names **Integrations** so the user connects it in one click.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** Four small slices (§1 grants, §2 onboarding context, §3 output destinations, §4 event durable tasks) sharing one user journey.
- **Alternatives considered:** Gating event durable tasks behind a per-trigger flag and per-fleet spend cap; rejected by Indy as unnecessary ceremony.
- **Patch-vs-refactor verdict:** a **patch** tightening existing seams across `afd_gate`, `afd_fleet`, and `afr_agent`.

## Discovery (consult log)

- **Consults** — Dec 10, 2026: Owner rulings locked:
  > Owner (Indy, Dec 10, 2026 21:41): "I dont want too many approvals, when i connected slack or github i granted the grant so donot add complexity and crap. I dont want a allow_durable_task crap and budget crap" — context: workspace connection grants access directly; no `allows_durable_task` flag; no per-fleet budget table.
  > Owner (Indy, Dec 10, 2026 21:46): "the soak testing must move to milestone set 2 end. and upon completing all memory and so on push the singe PR, with the M269 still active, when it deploys then we can run the soak" — context: soak testing runs after `M269` deploys.
- **Model reviews** — pending `EGM` review before moving to `active/`.
- **Open blockers** — none.
- **Deferrals and transfers** — none.
