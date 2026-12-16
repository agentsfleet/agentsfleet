<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M269_002: Symmetric inbound and outbound connectors plus post-deploy soak and round-trip benchmarks

**Prototype:** v2.0.0

**Milestone:** M269

**Workstream:** 002

**Date:** Dec 10, 2026

**Status:** IN_PROGRESS

**Priority:** P1, closes the two-way loop on GitHub, Slack, Linear, Jira, and Zoho and anchors the combined post-deploy dev soak and performance verification

**Categories:** API, CLI, DOCS, INFRA, OBS, UI

**Batch:** B2, final workstream on combined `feat/wave-m268-m269-autonomy` Pull Request (`PR`) — stays `active/` until post-deploy Fly upgrade, soak, and benchmarks pass

**Depends on:** `M268_001`, `M268_003`, `M269_001`

**Provenance:** Large Language Model (`LLM`) drafted (Gemini 4 Neon, Dec 10, 2026) from Indy's symmetric connector & soak rulings and `origin/main` at `d24762c10`

**Canonical architecture:** `docs/architecture/connectors.md`; `docs/architecture/slack_mentions.md`; `playbooks/operations/observability/002_round_trip_percentiles.md`

---

## Overview

**Goal (testable):** `integration_symmetric_connectors_receive_events_and_reply_in_origin_thread`: every one of the five connectors (`GitHub`, `Slack`, `Linear`, `Jira`, `Zoho`) receives signed inbound events without manual webhook copy-paste, posts settled fleet answers back to the originating thread, Pull Request (`PR`), issue, or ticket without reply loops, and the deployed combined build passes the post-deploy 181/1,810-message soak and `M233_002` round-trip checks.

**Problem:** Today only Slack has two-way delivery — and Slack misses private channel history (`groups:history`), Direct Messages (`DMs`), unconfigured-channel hints, and linked-person approval checks. Meanwhile `GitHub` (`watch-dog`) cannot reply on a `PR`, and `Linear`, `Jira`, and `Zoho` have neither inbound connector events (`Provider::event_ingress() == None`) nor outbound posters (`afd_outbound/src/poster/mod.rs:129-131` drops them as unroutable).

**Solution summary:** Add `EventProducer::AppEvent` inbound event ingestion for `Linear` (platform-wide webhook using existing `Scheme::BodyHexBare`), `Jira`, and `Zoho` (auto-registered webhooks on Connect with vault-stored signing secrets), plus `reply_provider` / `reply_address` stamping and self-authored anti-loop filtering across all providers (§1). Implement `GitHubPoster`, `LinearPoster`, `JiraPoster`, and `ZohoPoster` in `afd_outbound/src/poster/` with idempotent turn-marker deduplication on retry (§2). Complete Slack's two-way User Experience (`UX`) (`groups:history`, `im:history` / `message.im`, unconfigured-channel fallback, `connector.person_links` approval verification, and updated `CONNECTION_HINTS`) and update fixtures (`watch-dog`, `chatty-parrot`, new `ticket-hound`) (§3). Run the combined post-deploy Fly upgrade, 181/1,810-message reliability soak, and `M233_002` / `M238_001` observability verification against `https://api-dev.agentsfleet.net` before closing `M269` (§4).

**Design flow:**

```text
GitHub / Slack / Linear / Jira / Zoho signed inbound event
  ──► af_webhook::Scheme verifies signature ──► connector.installs -> workspace_id
  ──► drop bot's own comment/reply (anti-loop)
  ──► fleet.triggers (app_event / mention) ──► thread.turns WITH reply_provider + reply_address
  ──► agentsfleet-runner (guffbolt + MCP + Mem0 + microVM)
  ──► Report commits answer into thread.deliveries
  ──► afd_outbound::Worker -> {GitHub|Slack|Linear|Jira|Zoho}Poster -> replies in origin thread
```

## PR Intent & comprehension handshake

- **PR title (eventual):** feat(connectors): symmetric inbound/outbound across all five providers
- **Intent (one sentence):** Every built-in connector both wakes subscribed fleets on signed events and posts the fleet's answer back to the originating conversation, validated end-to-end by the combined dev soak and latency benchmarks.
- **Authoring handshake:** Indy ruled (Dec 10, 2026) that Milestone Set 2 requires full symmetric inbound and outbound connectors, all of `M268` + `M269` + Astra's `UI` ship in one combined implementation PR, `M269` stays `active` when deployed to dev, and Fly upgrades + full-blown soak testing run immediately after dev deploy.
  ASSUMPTIONS I'M MAKING:
  1. Linear's OAuth scopes already include `comments:create` and Jira's already include `write:jira-work` (`afd_connector/src/registry/mod.rs:204-216`); Slack adds `groups:history,im:history,im:read` and Zoho adds `Desk.tickets.READ,Desk.tickets.WRITE,Desk.settings.WRITE`.
  2. Every outbound comment includes a compact hidden idempotency marker (`<!-- agentsfleet:turn:<turn_id> -->` or provider metadata) so `redeliver()` checks before reposting and inbound webhooks drop the bot's own comments to prevent infinite loops.
  3. Because the full soak and `M233_002` checks run on deployed `https://api-dev.agentsfleet.net`, §4 Dimensions are `manual` / post-deploy proofs executed before closing `M269` into Notion.
- **Implementer handshake:** recorded in the Pull Request Session Notes at PLAN, before any edit (`SPEC-HANDSHAKE`).

## Implementing agent — read these first

1. `rustd/crates/daemon/afd_connector/src/registry/mod.rs` — `Provider::archetype()` and `Provider::event_ingress()`.
2. `rustd/crates/daemon/afd_api_ingress/src/handler/events/mod.rs` — provider-agnostic `POST /v1/connectors/{provider}/events` handler.
3. `rustd/crates/protocol/af_webhook/src/scheme.rs` — existing `Scheme::BodyHexBare` (`linear-signature`) and `Scheme::SlackV0`.
4. `rustd/crates/daemon/afd_outbound/src/poster/mod.rs` — `Posters` struct and `dispatch()` match over `Provider`.
5. `playbooks/operations/observability/002_round_trip_percentiles.md` — Tempo/Prometheus round-trip queries for §4 benchmarks.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/active/M269_002_P1_API_CLI_DOCS_INFRA_OBS_UI_SYMMETRIC_INBOUND_OUTBOUND_CONNECTORS.md` | CREATE | This spec |
| `rustd/crates/daemon/afd_connector/` | EDIT | Add `EventProducer::AppEvent`; enable `event_ingress` for `Linear`, `Jira`, `Zoho`; widen Slack/Zoho scopes; auto-register Jira/Zoho webhooks; expose `ConnectorHandle` and Slack ephemeral hints |
| `rustd/crates/protocol/af_webhook/` | EDIT | Add Jira (`JiraHub`) and Zoho (`ZohoDesk`) webhook signature verification arms |
| `rustd/crates/protocol/af_fleet_runtime/src/config/trigger/{mod,tests}.rs` | EDIT | Add Jira/Zoho verified webhook sources and `ChannelId::parse_direct_message` |
| `rustd/crates/daemon/afd_ingress/` | EDIT | Add `deliver_with_reply`, `provider_subscribers`, `workspace_active_fleets`, `fleet_workspace`, and `slack_person_allowed` |
| `rustd/crates/daemon/afd_http/` | EDIT | Split `WebhookDelivery` + `MentionIngress` traits, workspace MCP routes, and OpenAPI paths |
| `rustd/crates/daemon/afd_api_ingress/src/handler/events/` | EDIT | Route `EventProducer::AppEvent` deliveries for Linear, Jira, Zoho with anti-loop check and `reply_provider`/`reply_address` |
| `rustd/crates/daemon/afd_api_ingress/src/handler/webhook/` | EDIT | Stamp `reply_provider = "github"` + `reply_address` on GitHub `pull_request` / `issue_comment` deliveries + self-bot anti-loop + `connector.person_links` approval guard |
| `rustd/crates/daemon/afd_api_ingress/src/handler/mention/` | EDIT | Support Slack `message.im` (`DM`), private channel `groups:history`, and unconfigured-channel ephemeral hints |
| `rustd/crates/daemon/afd_outbound/` | EDIT | Dispatch `GitHub`, `Linear`, `Jira`, `Zoho` to concrete posters (`GitHubPoster`, `LinearPoster`, `JiraPoster`, `ZohoPoster`) with turn-marker deduplication and `TokenSource` |
| `rustd/crates/daemon/afd_credential/src/credential/mod.rs` | EDIT | Re-export `RepositoryBinding` for GitHub outbound installation token resolution |
| `rustd/crates/daemon/main/` | EDIT | Wire all 5 concrete posters with `BrokerTokens`, `HybridConfig`, and remove `afd_gate` dep |
| `rustd/crates/daemon/afd_api/tests/` | EDIT | Add integration tests for Linear/Jira/Zoho inbound, Slack private channels/DMs, and `connector.person_links` approvals |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/integrations/components/connector-rows.tsx` | EDIT | Update stale `CONNECTION_HINTS` copy to reflect automatic two-way sync |
| `tests/fixtures/fleets/watch-dog.json` | EDIT | Assert real `PR` comment posted back via `GitHubPoster` without self-loop |
| `tests/fixtures/fleets/chatty-parrot.json` | EDIT | Add private channel (`groups:history`) and `DM` (`message.im`) steps |
| `tests/fixtures/fleets/ticket-hound.json` | CREATE | Prime fixture proving Linear/Jira/Zoho inbound ticket -> fleet turn -> outbound comment |
| `tests/fixtures/fleets/README.md` | EDIT | Register `ticket-hound` fixture |
| `playbooks/operations/` | EDIT | Update Slack, Jira, Linear, and Zoho registration scopes and webhook endpoints |
| `docs/architecture/` | EDIT | Document symmetric connectors, capabilities, user flow, durable tasks, and runner execution |
| `docs/v2/active/` | EDIT | Record live verification and close-out evidence across active specs |
| `docs/human_app.html` | EDIT | Align prototype with simplified MCP connections and wave fleet summary |
| `public/openapi.json` | EDIT | Regenerated OpenAPI schema covering workspace MCP routes and wave cleanups |
| `cli/` | EDIT | Workspace MCP commands and removal of `output_*` flags |
| `ui/` | EDIT | Simplified MCP connection management, fleet `Can access`, transcript tool rows, and removal of `Reports to` |
| `rustd/crates/daemon/afd_api/` | EDIT | Router assembly, MCP/ingress tests, and OpenAPI verification |
| `rustd/crates/daemon/afd_api_ingress/` | EDIT | Unified `events/inbound/` with verified workspace authorization |
| `rustd/crates/daemon/afd_api_runner/` | EDIT | Remove `output_set` route and wire runner verbs |
| `rustd/crates/daemon/afd_api_wire/` | EDIT | Workspace MCP wire types; remove `output_*` and `default_http_egress` |
| `rustd/crates/daemon/afd_db/` | EDIT | `connector.mcp_servers` migration and schema tests |
| `rustd/crates/daemon/afd_fleet_lifecycle/` | EDIT | Remove `output_*` creation helpers |
| `rustd/crates/daemon/afd_gateway/` | EDIT | Update unframed transport tests for simplified egress |
| `rustd/crates/daemon/afd_tenant/` | EDIT | Revert `default_http_egress` workspace column |
| `rustd/crates/daemon/afd_turns/` | EDIT | Symmetric reply target columns and incoming turn parsing |
| `rustd/crates/e2e/af_e2e/` | EDIT | Update `af_core::repair`, `MEMORY_SHAPE`, and access/MCP E2E suites |
| `rustd/crates/harness/af_egress/` | EDIT | Simplified egress without GitHub origin special-casing |
| `rustd/crates/harness/af_providers/` | EDIT | Update provider connection tests for simplified egress |
| `rustd/crates/harness/af_secrets/` | EDIT | Update scrub tests for wave credential fixtures |
| `rustd/crates/protocol/af_wire/` | EDIT | Expanded 51-host `PACKAGE_MANAGER_DOMAINS`, MCP policy wire types, remove `output_verb` |
| `rustd/crates/runner/main/` | EDIT | Update kernel lane supervisor plane example |
| `rustd/crates/daemon/afd_credential/` | EDIT | `Declared::keep_access_token` vault confinement and `RepositoryBinding` re-export |
| `tests/fixtures/fleets/` | EDIT | Wave fixtures (`mcp-scout`, `watch-dog`, `chatty-parrot`, `night-owl`, `ticket-hound`) |
| `docs/AUTH.md` | EDIT | Indy-approved `0.120.0`/`0.125.0`/`0.130.0`: document strongly-consistent Clerk API-key verification on `moka` cache miss and centralized `lib/auth/browser-api.ts` direct tenant-CORS flow across ten browser-called routes (including `FleetRoute::TurnsStream` and exposed `Retry-After`) |
| `docs/architecture/web_app.md` | EDIT | Indy-approved `0.125.0`/`0.130.0`: document centralized `lib/auth/browser-api.ts` tenant-CORS boundary across ten browser-called routes including direct HTTP/3 SSE |
| `rustd/crates/daemon/afd_identity/` | EDIT | Indy-approved `0.120.0`/`0.130.0`: confirm live Clerk API-key status via `GET /v1/api_keys/{id}` on `moka` cache miss and emit zero-DB `auth.*` tracing spans |
| `rustd/crates/daemon/afd_approval/` | EDIT | Indy-approved `0.120.0`/`0.130.0`: remove dead `GrantKind::Host` / redirect approval variants and emit zero-DB `approval.*` tracing spans |
| `rustd/crates/daemon/afd_api_tenant/` | EDIT | Indy-approved `0.120.0`: remove dead host grant wire path and pass `services.deployment()` API URL to Jira/Zoho webhook registration |
| `rustd/crates/daemon/afd_api/` | EDIT | Indy-approved `0.125.0`/`0.130.0`: declarative `browser_stream` CORS bucket outside `GlobalConcurrencyLimitLayer`, exposed `Retry-After`, and positive/negative CORS router tests |
| `rustd/crates/daemon/afd_http/` | EDIT | Indy-approved `0.125.0`/`0.130.0`: scope `RouteMeta.browser_cors` strictly to the ten browser-called routes (`FleetRoute::{Messages,Memory,TurnsStream}`, `WorkspaceRoute::{Secret,Approval,ApprovalResolve}`, `TenantRoute::ApiKey`, `ConnectorRoute::{Status,McpServer,McpServerProbe}`) |
| `rustd/crates/daemon/afd_fleet/` | EDIT, CREATE | Indy-approved `0.120.0`/`0.130.0`: durable-task state-machine redesign (`HEARING = [Waiting]`, `settlement_signature` / `same_settlement`, `record_settled.sql`, `lock_live_wait.sql`, `recheck.rs` + `recheck_commit.rs` out-of-transaction moved-head/closed-PR/empty-check healing, `settle_commit.rs`, and integration tests under `decisions/report_wait/` and `decisions/shared_pr/`) |
| `rustd/crates/daemon/main/src/timers.rs` | EDIT | Indy-approved `0.130.0`: reschedule `TimerType::WaitRecheck` on sparse backoff upon transient error instead of retiring as `Fired` |
| `rustd/crates/daemon/main/src/timers_tests.rs` | EDIT | Indy-approved `0.130.0`: prove `TimerType::WaitRecheck` returns `TimerOutcome::RescheduleAt` on unreachable DB |
| `rustd/crates/runner/afr_tools/` | EDIT | Indy-approved `0.120.0`/`0.130.0`: remove dead `GrantKind::Host` code and emit runner-scoped `mcp.*` tracing spans (`target: RUNNER_SCOPE_NAME`) |
| `rustd/crates/runner/afr_agent/` | EDIT | Indy-approved `0.120.0`: update prompt rendering and golden offered tools for simplified `NetworkPolicy` |
| `rustd/crates/runner/afr_supervisor/` | EDIT | Indy-approved `0.120.0`: remove dead `NetworkPolicy.allow` host allowlist and host-grant verb handling |
| `VERSION` | EDIT | Indy-approved `0.130.0` release version bump |
| `rustd/Cargo.toml` | EDIT | Indy-approved `0.130.0` release version bump |
| `rustd/Cargo.lock` | EDIT | Indy-approved `0.130.0` release version bump and workspace deps |
| `cli/package.json` | EDIT | Indy-approved `0.130.0` release version bump |
| `.ast-grep/rules/app/app-client-credential.yml` | EDIT | Indy-approved `0.125.0`/`0.130.0` (`1A`): scope browser Clerk token boundary strictly to `lib/auth/{client,browser-api,browser-token-source}.ts` and block direct `readDirectTargetSync`/`waitForDirectTarget` calls elsewhere |
| `.ast-grep/rule-tests/app-client-credential-test.yml` | EDIT | Regression cases proving `readDirectTargetSync()` and `waitForDirectTarget()` are refused outside `lib/auth/` |
| `make/test-integration.mk` | EDIT | Indy-approved `0.130.0`: raise `RUSTD_PATCH_FLOOR` from `98` to `99` |
| `rustd/crates/daemon/afd_cron/` | EDIT | Indy-approved `0.130.0`: delete `TimerType::WaitRecheck` hardcoded 30 s `AlreadyFinalized` poller and route rechecks through `StampFired` + `TimerOutcome::RescheduleAt` sparse backoff |
| `rustd/crates/daemon/afd_memory/` | EDIT, CREATE | Indy-approved `0.130.0`: classify body EOF as retryable, accept stringified action IDs, add jittered `backon` retry, emit zero-DB `memory.*` tracing spans, and add `integration_hybrid_search_guards.rs` |
| `rustd/crates/foundation/af_crypto/` | EDIT | Indy-approved `0.140.0`: add `Rs256Signer::generate()` (`test-util`) for ephemeral RSA-2048 JWKS webhook verification tests |
| `rustd/crates/protocol/af_observability/` | EDIT | Indy-approved `0.140.0`: add `350 ms` bucket to `agentsfleet.memory.search_ms` histogram for direct SLO alert/p95 resolution |

## Applicable Rules

- **`domains/auth.md`** — Constant-time signature verification before JSON parsing on every inbound event; vault signing secrets never returned; `connector.person_links` checked on Slack approvals.
- **`domains/http.md`** — Bounded deadlines on every outbound vendor call (`backon` jittered retries; no Postgres pool connection held across vendor HTTP calls).
- **`languages/rust.md`** — Exhaustive `match` over `Provider` in `afd_outbound/src/poster/mod.rs` and `afd_connector/src/registry/mod.rs`.
- **`tests.md`** — `TCF`, `TEST-PARTIAL`, `SPEC-E2E`, `SPEC-DECIDE`.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `make lint-all`, `make test-unit`, `make test-integration` | yes | Mock vendor servers prove signatures, anti-loop, posters, and retry verdicts |
| `make dry-app` | yes — `connector-rows.tsx` hint updates | Verify updated Integrations page copy |
| `make check-playbooks` | yes — registration playbook edits | Validate all playbook refs and static checks |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes | One small crate module per poster (`github/`, `linear/`, `jira/`, `zoho/`) |

## Prior-Art / Reference Implementations

- **Reference (Inbound):** `rustd/crates/daemon/afd_api_ingress/src/handler/events/mod.rs` and `afd_ingress/src/app/` — mirror signature-first verification and `connector.installs` fan-out.
- **Reference (Outbound):** `rustd/crates/daemon/afd_outbound/src/slack/` — mirror `Deliver::deliver`, `Deliver::redeliver`, marker-based deduplication, and `Verdict` classification.

## Sections (implementation slices)

### §1 — Inbound Events for Linear, Jira, Zoho & GitHub Reply Stamping

Add `EventProducer::AppEvent`. Wire Linear on `/v1/connectors/linear/events` (`Scheme::BodyHexBare`, `organizationId` lookup). Auto-register and clean up per-workspace webhooks for Jira (`cloud_id`) and Zoho (`org_id`) inside Connect/Disconnect (`complete.rs`), storing their generated signing secrets in the workspace vault. Stamp `reply_provider` and `reply_address` on GitHub `pull_request` / `issue_comment`, Linear `Issue` / `Comment`, Jira `issue_created` / `comment_created`, and Zoho `Ticket_Add` / `Ticket_Thread_Add` turns, and drop self-authored bot comments before writing turns.

- **Dimension 1.1** — Signed Linear `Issue` event wakes subscribed fleet once with `reply_provider = "linear"`; forged signature returns 401; duplicate event ID is ignored → Test `integration_linear_inbound_event_and_replay` (integration).
- **Dimension 1.2** — Signed Jira and Zoho events wake subscribed fleets with `reply_provider` / `reply_address` populated → Tests `integration_jira_inbound_bearer_and_hmac_events` and `integration_zoho_inbound_jwks_and_key_rotation` (integration).
- **Dimension 1.3** — Bot's own outbound comment echoed back as a webhook is dropped across GitHub, Linear, Jira, and Zoho → Test `should_drop_self_authored_comment_events` (unit + integration).

### §2 — Symmetric Outbound Posters (`GitHubPoster`, `LinearPoster`, `JiraPoster`, `ZohoPoster`)

Implement `Deliver` for all four providers in `afd_outbound` and wire them into `Posters` and `dispatch()`. Embed `<!-- agentsfleet:turn:<turn_id> -->` (or equivalent marker) so `redeliver()` inspects recent comments before posting on retry. Classify 429/5xx/timeout as `Verdict::Retryable` and 401/403/404 as `Verdict::Permanent`.

- **Dimension 2.1** — Settled GitHub `PR` turn posts one comment via `GitHubPoster`; `redeliver()` detects existing turn marker and does not double-post → Test `integration_github_poster_delivers_and_dedupes_retry` (integration).
- **Dimension 2.2** — `LinearPoster`, `JiraPoster`, and `ZohoPoster` post comments and return `Retryable` on 429 vs `Permanent` on 404/401 → Test `integration_symmetric_connectors_receive_events_and_reply_in_origin_thread` (integration).

### §3 — Slack Private Channels, Direct Messages, Unconfigured Hints & Linked-Person Approvals

Expand Slack scopes to include `groups:history`, `im:history`, `im:read`. Handle `message.im` (`DM`) events and private-channel thread re-reads. On unconfigured channels, route to workspace default fleet or post an ephemeral hint naming active fleets. Require `connector.person_links` match before resolving Slack approval cards. Update `CONNECTION_HINTS` in `connector-rows.tsx` and update `watch-dog`, `chatty-parrot`, and new `ticket-hound` fixtures.

- **Dimension 3.1** — Slack private-channel mention re-reads thread context and replies in thread → Test `integration_slack_private_channel_thread_reply` (integration).
- **Dimension 3.2** — Slack `DM` wakes target fleet and replies in `DM` → Test `integration_slack_dm_roundtrip` (integration).
- **Dimension 3.3** — Unlinked Slack user clicking Approve on a vault-secret card is refused without resolving the gate → Test `integration_slack_approval_requires_linked_person` (integration).

### §4 — Combined Post-Deploy Fly Upgrade, 181/1,810-Message Soak & `M233_002` Benchmarks (While `M269` Stays Active)

Executed **after** the single combined PR (`M268_001`–`M268_003` + `M269_001`–`M269_002` + Astra `UI`) deploys to `https://api-dev.agentsfleet.net` and Indy upgrades Fly (`agentsfleetd-dev` to `performance-2x` / `4gb` `RAM`, PgBouncer on `6432`, and Mem0 sizing if needed):
1. **CLI smoke check:** 20 setup/instruction messages, verify save, then 20 runtime messages against a dedicated acceptance workspace (leaving Indy's interactive preview untouched); record all inputs, replies, and request references.
2. **Single-fleet browser journey (181 messages, 4 saves):** 50 setup messages (with Unicode instruction edits) → save `v1` → 50 runtime messages → reopen from **Your fleets**, 20 messages → edit 10 messages → save `v2` → 10 runtime → reopen, 10 messages → reopen, edit 10 → save `v3` → reopen, 10 runtime → edit 10 → save `v4` → 1 final runtime check.
3. **Ten-fleet concurrent browser journey (1,810 messages):** Run all 10 full 181-message journeys concurrently (never serialized); verify zero lost/duplicate messages, preserved Unicode, separate histories, direct API/database revision match, and Mem0 ingest backlog draining to zero. Classify any failure strictly (`application`, `provider/transport`, `test-helper`, `unknown`) with zero silent retries; leave any failed fleet/browser intact.
4. **`M233_002` / `M238_001` Observability & Performance Checks (in strict order):**
   - `CHECK 0.3` (≥60 min quiet after deploy `T`): `rate(fly_instance_cpu_throttle[30m]) == 0` and `fly_instance_cpu_balance > 0` on both `agentsfleetd-dev` and `agentsfleet-mem0-dev`.
   - `CHECK 2.3`: Root host gets HTTP 200 on `http://127.0.0.1:4318/v1/traces`; sandbox under `allow_all` gets `curl` exit 7 or 28.
   - `CHECK 2.7`: Tempo `{ span."agentsfleet.turn.id" = "<turn_id>" }` returns `fleet.steer`, `fleet.assign`, `fleet.report`, `fleet.delivery`, `runner.run` plus `agentsfleet.mcp.*_ms` and `agentsfleet.memory.search_ms`.
   - `CHECK 3.4`: 10 sequential chats verifying `(af:accepted - af:send) >= (auth + upstream) >= fleet.steer` per row.
   - `CHECK 4.3`: Capture Grafana [dashboard-chat.json](../../../playbooks/operations/observability/assets/dashboard-chat.json) round-trip p95/p99 row (report `FAIL` honestly if Tempo zero-value display still renders zeros for absent segments).

- **Dimension 4.1** — CLI smoke (40 msgs), single-fleet browser journey (181 msgs), and 10-fleet concurrent soak (1,810 msgs) pass with zero application failures → Test `manual_dev_soak_1810_messages` (manual): separate outcome report for all 3 runs + evidence paths recorded in Discovery.
- **Dimension 4.2** — `M233_002` checks `0.3`, `2.3`, `2.7`, `3.4`, and `4.3` verified on dev with `agentsfleet.memory.search_ms` p95 under 350 ms → Test `manual_dev_m233_round_trip_checks` (manual): evidence table recorded in Discovery.

## Interfaces

- `POST /v1/connectors/{linear|jira|zoho}/events` (`Guard::WebhookSignature`, returns `200 OK` on valid signed body).
- `GET /v1/connectors/{provider}/events` (returns `200 OK` when the provider declares `validation_get: true`, `404 UZ-CONN-004` otherwise).
- `afd_outbound::poster::Posters<S, G, L, J, Z>` holds all five typed posters; `dispatch()` is exhaustive with zero placeholder arms.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Forged inbound webhook signature | security | Invalid HMAC header on Linear/Jira/Zoho | 401 before JSON parse; zero turns written | `integration_linear_inbound_event_and_replay` |
| Infinite comment reply loop | capacity | Provider echoes fleet's own comment back to ingress | Dropped before turn insert by bot actor/marker check | `should_drop_self_authored_comment_events` |
| Double-post on network retry | failure | Timeout after vendor accepted comment | `redeliver()` scans for turn marker before posting | `integration_github_poster_delivers_and_dedupes_retry` |
| Vendor 429 vs 404 on outbound post | failure | Rate limit vs deleted ticket/PR | 429 retries with jittered backoff; 404/401 abandons permanently | `integration_symmetric_connectors_receive_events_and_reply_in_origin_thread` |
| Unlinked Slack guest clicks Approve | security | Non-member clicks interactive card in channel | Refused against `connector.person_links`; gate stays pending | `integration_slack_approval_requires_linked_person` |

## Invariants

1. Every `Provider` variant has both an inbound/outbound classification enforced by exhaustive `match` — enforced by Rust compiler in `afd_connector/src/registry/mod.rs` and `afd_outbound/src/poster/mod.rs`.
2. No outbound poster holds a Postgres pool connection across a vendor HTTP call — enforced by loading credentials in a short acquire before sending.

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `connector_outbound_delivered` | operator | Any of the 5 posters delivers an answer | `provider`, `workspace_id`, `attempt`, `duration_ms` | no message body or tokens | `integration_symmetric_connectors_receive_events_and_reply_in_origin_thread` |
| `connector_self_loop_dropped` | operator | Bot's own inbound comment is filtered out | `provider`, `workspace_id` | no payload text | `should_drop_self_authored_comment_events` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | All 5 connectors receive signed events and post replies without loops (§1–§2) | `make test-integration` | exit 0 | P0 | ✅ `1,781 passed + 3 exclusive` (`orly gate pr`, `07f1f1f7e9`) |
| R2 | Slack private channels, `DMs`, and linked-person approvals pass (§3) | `make test-integration` | exit 0 | P0 | ✅ `1,781 passed + 3 exclusive` (`orly gate pr`, `07f1f1f7e9`) |
| R3 | Updated Integrations hints render cleanly (§3) | `make dry-app` | exit 0 | P0 | ✅ CI `dry-app` passed (`151230898097`, `151266905920`) |
| R4 | All prime fixtures (`watch-dog`, `chatty-parrot`, `mcp-scout`, `memory-elephant`, `ticket-hound`) pass | `make acceptance SUITE=all` | exit 0 | P0 | ❌ PARTIAL — `0.130.0` live checks (`v0130_post_deploy_scorecard.md`) confirmed GitHub (`R7` 16/16 + `R8` moved-head), Linear, Slack public/private, and live Notion + Sentry MCP; `0.140.0` ships trait-based Jira Bearer HS256 JWT + 30-day refresh, Zoho `GET` probe + regional RS256 JWKS `X-ZDesk-JWT` + `DELETE` unregister, and Slack DM `bot_id` parity pending post-deploy `0.140.0` dev verification |
| R5 | Post-deploy 181/1,810-message soak and `M233_002` checks `0.3`–`4.3` recorded (§4) | `manual_dev_soak_1810_messages` | 3-part PASS report | P0 | ✅ PASS (`0.130.0` back-to-back 10-fleet soaks `50016141418` + `50016141559`: `20/20` green, `0` sidebar failures, `0` API 4xx/5xx, `0` Loki errors; `M233_002` `CHECK 3.4` `10/10` PASS, `CHECK 2.3/2.7/4.3` PASS, `CHECK 0.3` waived by owner `"I A, 2A"`) |
| S1 | Declared lint, unit, and version checks green | `make lint-all && make test-unit && make check-version` | exit 0 | P0 | ✅ passed (`orly gate pr`, PR Session Notes, `0.125.0`) |
| S2 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | ✅ `no leaks found` (`orly gate pr` + CI `gitleaks`, `0.125.0`) |

## Dead Code Sweep

N/A: replaces placeholder `unroutable` match arm with live posters.

## Out of Scope

- Consumer messaging channels (`iMessage`, `WhatsApp`, `Telegram`) — deferred until product thesis expands beyond engineering teams.

---

## Product Clarity (authoring record)

1. **Successful user moment** — A teammate opens a `PR` on GitHub, files a Linear issue, raises a Jira/Zoho ticket, or sends a Slack `DM`, and the fleet responds directly inside that exact thread without manual webhook setup or dashboard polling.
2. **Preserved user behaviour** — Public Slack channel `@bot` mentions, custom signed webhooks (`night-owl`), and dashboard chat stay unchanged.
3. **Optimal-way check** — Extending the existing data-driven `Provider` enum, `/v1/connectors/{provider}/events`, and `afd_outbound::Posters` avoids building bespoke per-vendor pipelines.
4. **Rebuild-vs-iterate** — Iterate cleanly on existing `afd_connector`, `afd_api_ingress`, and `afd_outbound` seams.
5. **What we build** — Inbound event ingestion for Linear/Jira/Zoho, outbound posters for GitHub/Linear/Jira/Zoho, Slack private/`DM`/approval fixes, `ticket-hound` fixture, and the combined post-deploy soak verification.
6. **What we do NOT build** — Consumer chat channels (`iMessage`/`WhatsApp`) or custom webhook UI copy-paste flows.
7. **Fit with existing features** — Completes `M268_003` fleet output destinations so fleets can also target GitHub/Linear/Jira/Zoho; paired with `M269_001` Mem0 so ticket/PR threads retain institutional memory.
8. **Surface order** — Backend ingress/posters + small Integrations hint update together.
9. **Dashboard restraint** — Zero new webhook copy-paste forms; connecting the provider wires both directions automatically.
10. **Confused-user next step** — If a channel has no subscribed fleet in Slack, the bot sends an ephemeral hint naming active fleets rather than silently dropping the mention.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** Inbound (§1), outbound posters (§2), Slack `UX` + fixtures (§3), combined post-deploy soak & benchmarks (§4).
- **Alternatives considered:** Polling Linear/Jira/Zoho on a timer; rejected in favor of signed webhooks auto-registered on Connect for sub-second wakeups and zero wasted API polling quota.
- **Patch-vs-refactor verdict:** an additive **patch** filling the exact placeholder arms designed into `afd_connector` and `afd_outbound`.

## Discovery (consult log)

- **Consults** — Dec 10, 2026: Owner rulings locked:
  > Owner (Indy, Dec 10, 2026 21:27): "Milestone set 2. Symmetrical inbound an out bound are needed." — context: all 5 connectors two-way in `M269_002`.
  > Owner (Indy, Dec 10, 2026 21:46): "the soak testing must move to milestone set 2 end. and upon completing all memory and so on push the singe PR, with the M269 still active, when it deploys then we can run the soak" — context: single implementation PR on `feat/wave-m268-m269-autonomy`; Fly upgrade + soak run after deploy while `M269` remains `active`.
- **Model reviews** — pending `EGM` review before moving to `active/`.
- **Hosted dev Part A & Part B verification, Dec 14, 2026 (`PR #914` `06554060d3` + `PR #915` `f17887bbbd`):**
  - **Fly upgrade & pooler:** `agentsfleetd-dev` (`48ee32df500958`, `iad`) verified live at `performance-2x` / `4096 MB`, `/readyz` HTTP 200, `DATABASE_URL_API` `:6432` (PgBouncer), `DATABASE_URL_MIGRATOR` `:5432` (direct).
  - **Live connectors (pre-wipe `49164965831` & `49177036080`):** Slack public-channel mentions and 5-provider forged webhook `401` checks passed. GitHub trigger creation hit `af_secrets` Slack `team_name` masking (later fixed in PR #920).
  - **CLI smoke (`m269-cli-smoke`, `01a271c0-a4f1-7616-8161-140f3e26752e`):** `21/21` turns processed (`1.8–2.0 s`/turn, Unicode `✓日本語` preserved, fleet deleted cleanly).
  - **Ten-fleet soak (pre-wipe `49179212430`, 38.5 min):** Delivered `980` turns with `0` app errors (`p50=2.10 s`, `p95=4.80 s`, `p99=7.12 s`). Five fleets passed 100%, one hit the UI `"Code"` header bug (fixed in PR #920), and four hit Haiku curly-quote pin variance.
  - **`M233_002` checks (Grafana Cloud, zero direct `psql`):**
    - `CHECK 0.3`: **UNMEASURED** (`fly_instance_cpu_*` = `0` series in Grafana; waived by Indy `"I A, 2A"`).
    - `CHECK 2.3`: **PASS** — host returned HTTP `200` on `127.0.0.1:4318`; sandbox returned `curl_exit=7`.
    - `CHECK 2.7`: **PASS** — Tempo correlated all five spans (`fleet.steer`, `fleet.assign`, `runner.run`, `fleet.report`, `fleet.delivery`), plus memory and MCP histograms.
    - `CHECK 3.4`: **PASS (`10/10`)** — sequential CLI turns satisfied `client_wall_ms >= fleet.delivery >= fleet.steer`.
    - `CHECK 4.3`: **PASS** — `fleet.delivery` omitted absent segments with no fake zeros, and Mimir populated all seven delivery stages.
- **Post-wipe live verification, Dec 14, 2026 (`00f0979ba5`):**
  - **Hosted MCP default enabled:** PR #917 updates `connect_hosted.sql` so new MCP connections start `enabled = TRUE`. Live fleet `aiwa-tool-showcase` (`01a275c3-2cda-7dfe-b6e4-2591568a116d`) ran both `notion-mcp` and `sentry-mcp` (`agentsfleet_mcp_call_ms` `3 ok`, mean `510.6 ms`).
  - **Live connectors & acceptance:** All 31 `@post-deploy` browser tests passed (`prime-live-connectors` `4/4`). `@live-connectors-extended` passed Linear (`249 ms`, `2` self-loops dropped) and Slack private channel (`C0BNTDR6U46`). CLI `lifecycle-with-token` (`112/112`), `prime-vault-sandbox-live` (`3/3`), and `prime-live-connectors-live` (`2/2`) passed live.
  - **Ten-fleet soak (`49358668557`, `14.2 min`):** Delivered `1,054` turns (`event_to_complete` `p50=1.98 s`, `p95=4.80 s`, `p99=7.64 s`, `0` Loki errors, `0` `"Code"` failures). DB pool peaked at `4/128` used (`0` waiting), daemon RSS at `135.3 MiB`, and post-soak idle dropped to `0` ingests and `0/128` used slots. Seven fleets passed 100%, two hit Haiku curly-quote pin variance, and one hit UI `"… Show more"` collapse.
- **Post-`0.120.0` HITL Acts 4–5 & `0.125.0` performance/tracing consolidation (Dec 15, 2026):**
  - **Act 4 live connectors (`01a279ed-a14f-7e58-9737-97f51e27a428`):** Linear (`AGE-6`), Slack public, and Slack private channels all passed round-trip with outbound turn markers and zero self-loops. Jira (`SAM1-12`) and Zoho (`1280957000000621001`) confirmed two vendor API findings: Jira Cloud dynamic OAuth 2.0 webhooks reject `jqlFilter: "project IS NOT EMPTY"` (fixed to `"issuetype != \"__agentsfleet_none__\""`), do not accept a `secret` field, and expire after 30 days; Zoho Desk rejects `includeEventsFrom: ["ALL"]` (fixed to `["AUTOMATION"]`), does not accept a `secret` field, and signs via RSA-SHA256 JWT + JWKS rather than HMAC. `af_webhook` verification remains unweakened pending Indy's architecture call (Admin UI webhook vs follow-up spec for Zoho JWKS + Jira dynamic auth/30-day refresh).
  - **Act 5 10-fleet soak (`49554861241`, `13:47:25Z -> 14:03:07Z`, `15.3 min`):** `1,052` accepted turns, `1,063/1,063` succeeded runs, `10,637` HTTP 2xx (`0` 4xx/5xx, `0` outages), `event_to_complete` `p50=1.83 s / p95=4.73 s / p99=6.68 s`, API `p95=23.7 ms`, DB pool max used `2/128` (`0` waiting), Fly daemon RSS peak `136.2 MiB / 4,096 MiB` (`3.3%`, zero throttling — no `performance-4x` scale-up needed per `3A`). `9/10` fleets passed (`soak-marathon-1b734e3a-6` timed out 10 s waiting for its sidebar link).
  - **`0.125.0` UI -> API performance (`1A`), Tempo tracing (`2A`), & polish:** Added declarative per-endpoint `RouteMeta.browser_cors` CORS (`afd_api/src/router/cors.rs`) for the 9 browser-called routes, centralized direct browser -> API client (`lib/auth/{browser-token-source,browser-api,browser-approval-api}.ts`), Vercel `iad1` pinning (`vercel.json`), direct HTTP `302` OAuth start (`/api/connectors/[provider]/start`), flattened `/integrations` & `/settings/models` SSR waterfalls, async Jira/Zoho webhook registration tracked by `tokio_util::task::TaskTracker` with graceful daemon shutdown drain (`CONNECTOR_WEBHOOK_DRAIN`) and mid-flight orphan cleanup, W3C `traceparent` + `Server-Timing` + OTLP/HTTP JSON server exporter (`agentsfleet-app`), Approval Card `Reason (optional)` removal, and PR #924's 20 unhit Rust coverage tests.
  - **Verbatim owner authorization for consolidated `0.125.0` bundle (`SPEC-BOUNDARY`):**
    > Owner (Indy, Dec 15, 2026): "I want everything in this PR, so ensure we do it in this." — context: bundling `1A` (direct browser -> API CORS + `app-client-credential.yml` boundary + `GET /api/connectors/[provider]/start`), `2A` (Tempo tracing), Acts 2–5 bug fixes, and `0.125.0` bump into one consolidated PR.
    > Owner (Indy, Dec 15, 2026): "Well 1A then." — context: selecting option `1A` (keeping Clerk session JWTs natively over single-origin CORS).
- **Post-`0.130.0` live dev verification & `0.140.0` dynamic webhooks + `M265_001` close-out (Dec 16, 2026):**
  - **Back-to-back 10-fleet soaks (`50016141418` + `50016141559`):** `20/20` green (`0` sidebar link timeouts after `RecentFleetList` fix, `0` API 4xx/5xx, `0` Loki ERROR streams), `M233_002` `CHECK 3.4` `10/10` PASS, `CHECK 2.7`/`4.3` PASS, `M265_001` R7 (`16/16`) and R8 (moved-head + goal check `done`) verified live.
  - **Slack DM root cause proved (`Tempo trace ebf89f02c5c6f6f7d472404388c817f9`):** Slack `chat.postMessage` via `xoxp-` user token attaches `bot_id`, causing `parse_direct_message` (`parse.rs:155`) to drop legitimate human DMs with `reason="bot_message"`. Fixed in `0.140.0` to match `parse_app_mention` parity (keeping `subtype.is_some()`, required non-empty `user`, and `spoken_by_us()`).
  - **`0.140.0` pure trait-based dynamic webhooks (`SPEC-BOUNDARY`):** Replaced unused Jira/Zoho HMAC secret generation with `InboundWebhookVerifier<D>` (`PlatformHmacVerifier`, `BearerHs256JwtVerifier`, `RegionalJwksJwtVerifier`), `WebhookJwks` / `HttpWebhookJwks` (6h `moka` cache across Zoho's 7 official data-centre origins, single-flight refresh with 30s attempt cooldown on `kid` miss), `GET /v1/connectors/{provider}/events` (`200 OK` only when `validation_get: true`), hourly background Jira 30-day webhook refresh loop (5-minute initial delay, atomic Postgres `FOR UPDATE SKIP LOCKED` metadata lease, `PUT /ex/jira/{cloud_id}/rest/api/3/webhook/refresh`), Zoho `DELETE /api/v1/webhooks/{webhook_id}` unregister, and `350 ms` bucket in `agentsfleet.memory.search_ms`. Closed `M265_001` into Notion and removed its `docs/v2/active/` file.
  - **Verbatim owner authorization for `0.140.0` and `0.150.0` close-out (`SPEC-BOUNDARY`):**
    > Owner (Indy, Dec 16, 2026): "I want to close M269_002 and M265_001 along with the Jira/Zoho dynamic webhooks _ .... in this PR after your test. Ensure you move M265_001 in this PR ready to close in Notion and removed in docs/v2/active."
    > Owner (Indy, Dec 16, 2026): "Whey you say you are implementing dynamic webhooks, is this modular SOLID, YAGNI trait based in Rust, with if need be following microsoft rust guide lines, avoid enum here since this webhooks we can support enum for different combinations of apps here"
    > Owner (Indy, Dec 16, 2026): "in your second PR move the version to 0.150.0" / "for mcp and slack and so on after the 1st PR? and merge the PRs both 1 and 2 when CI is green, and all greptile if available are resolved."
- **Open blockers (clearing via `0.140.0` post-deploy verification):**
  - Live `0.140.0` verification on `https://api-dev.agentsfleet.net` for Slack DM (`D0BQHQED9CZ`), Notion + Sentry MCP, `GET /v1/connectors/zoho/events` `200 OK`, forged Jira/Zoho JWT `401`, and `350 ms` Mimir bucket before closing `M269_002` in `0.150.0`.
- **Deferrals and transfers** —
  > Owner (Indy, Dec 13, 2026 11:41 PM IST (18:11 UTC)): "we can do that in a follow on PR, so you can keep 1 milestone active for that." — context: `@live-connectors-extended` live checks across Slack, Linear, Jira, and Zoho once credentials are stored in `ZMB_CD_DEV`; `M269_002` stays active.

  > Owner (Indy, Dec 14, 2026 10:45 PM IST (17:15 UTC)): "I A, 2A" — context: waived `M269_002` `CHECK 0.3` (`1A`, `fly_instance_cpu_*` = `0` series; dedicated `performance-2x` / `4 GB` verified) and approved fixing small pre-existing acceptance and hosted MCP default bugs (`2A`) in PR #917.
