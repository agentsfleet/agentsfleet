<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M270_001: Direct Atomic Billing, Zero-Idle Workers, Standard OAuth CLI Login, and Declarative Env Control

**Prototype:** v0.110.0

**Milestone:** M270

**Workstream:** 001

**Date:** Dec 11, 2026

**Status:** DONE

**Priority:** P1, eliminates ~202 idle Postgres queries/min per replica, deletes ~4,500 lines of custom billing and auth machinery, closes Pull Request (`PR`) #908 coverage gaps, and collapses clean-wipe deploys into one manifest

**Categories:** API, CLI, DOCS, INFRA, OBS, UI

**Batch:** B1, standalone simplification and operational hardening milestone on `main` after `PR` #908 (`15667efdb`)

**Depends on:** none

**Provenance:** Large Language Model (`LLM`) drafted (Gemini 4 Neon, Dec 11, 2026) from Indy's explicit approvals and `origin/main` at `15667efdb`

**Canonical architecture:** `docs/architecture/billing.md`; `docs/architecture/concurrency.md`; `docs/architecture/config_reference.md`; `docs/architecture/observability.md`; `docs/AUTH_DEVICE_LOGIN.md`

---

## Overview

**Goal (testable):** An idle `agentsfleetd` replica executes 0 background Postgres queries over 10 seconds with `billing_settler` deleted and `otlp_export` holding zero database or Neural Autonomic Transport System (`NATS`) dependency, 50 concurrent direct wallet deductions on one tenant conserve exact balance with 0 deadlocks and 0 double-charges, Command-Line Interface (`CLI`) login completes via standard Clerk OAuth 2.0 Proof Key for Code Exchange (`PKCE`) and Device Authorization Grant on the `app.agentsfleet.net` facade with `identity.device_sessions` and `AUTH_SESSION_CODE_PEPPER` deleted, workflows load secrets directly via `1password/load-secrets-action` without retired secrets while `playbooks/lib/platform_secret_sync.sh all` and `.agents/skills/setup-environment/SKILL.md` cover admin vault priming (per Indy's Dec 12 ruling dropping `deploy/manifest.toml` / `scripts/env-ctl`), and Rust patch coverage holds >= 98.00%.

**Problem:** Five compounding defects remain on `main` after `PR` #908 (`15667efdb`): (1) `PR` #908 missed the 98% Rust patch coverage floor at 97.9839% (123 unhit lines, including 40 lines of inline `#[cfg(test)]` stubs and a broken GitHub webhook fixture); (2) `TrancheBiller` + `billing_settler` add 3 extra tables, ~2,100 lines of reservation code/tests, and a 2-second idle Postgres poll (60 queries/min); (3) `memory:ingest` (60 queries/min), `cron:timers` (~76–80 queries/min from boot-seeded 5s `LeaseReaper` + 30s `ApprovalSweep` + 30s cap), `checkpoint_maintenance` (every 5 minutes opening the vault even when empty), and `otlp_export` (5 queries/min mirroring static Postgres tables into Prometheus gauges) combine for ~202–206 idle queries/min per replica; (4) `agentsfleet login` relies on a custom Elliptic-Curve Diffie-Hellman (`ECDH`) + `identity.device_sessions` table + `AUTH_SESSION_CODE_PEPPER` secret instead of standard OAuth 2.0; (5) `OIDC_ISSUER` and `POSTHOG_API_KEY` remain Fly boot secrets, 1Password references and vault bag syncs drift across GitHub Actions Yet Another Markup Language (`YAML`) files and `playbooks/lib/platform_secret_sync.sh`, and clean-wipe bootstrap requires 14 manual steps.

**Solution summary:** Close `PR` #908 uncovered branches and extract inline test stubs (§1). Delete `credit_tranches`, `credit_holds`, `usage_settlement_queue`, `wallets.reserved_nanos`, `afd_billing/src/{tranche,settler}/`, and `billing_settler`, replacing them with `LedgerBiller` (fail-closed `balance_nanos > 0`) and a synchronous `billing.usage_events_settle()` trigger (§2). Convert `memory:ingest`, `cron:timers` (with on-demand `ExpiryReaper` and `ApprovalSweep`), and `checkpoint_maintenance` to wake-plus-exact-deadline loops mirroring `afd_outbound`, and delete `observations::refresh(database)` + its 5 database-polled gauges/panels so `otlp_export` has zero database or NATS dependency while emitting in-process tracing spans on model/schedule mutations (§3). Replace custom `identity.device_sessions` + `AUTH_SESSION_CODE_PEPPER` + ECDH login with standard Clerk OAuth 2.0 `PKCE` (`S256`) and Request for Comments (`RFC`) 8628 Device Grant hosted on `app.agentsfleet.net/oauth/{consent,device}`, move `OIDC_ISSUER` and `client_id` into `agentsfleetd.toml`, move `POSTHOG_API_KEY` into the `posthog-analytics` admin vault bag, and degrade `[checkpoint.storage]` when `PLATFORM_ADMIN_WORKSPACE_ID` is unset (§4). Simplify workflows on official `1password/load-secrets-action` (removing retired secrets + speeding up `coverage-kernel` Continuous Integration (`CI`) caching), add `posthog-analytics` and `all` target to `playbooks/lib/platform_secret_sync.sh`, and ship `.agents/skills/setup-environment/SKILL.md` (dropping the intermediate `deploy/manifest.toml` / `scripts/env-ctl` / `load-env-manifest` wrapper per Indy's Dec 12 ruling) (§5). Update architecture docs, OpenAPI, playbooks, and prove all verification gates (§6).

**Design flow:**

```text
Direct billing (§2):
  assign ──► LedgerBiller::check (SELECT balance_nanos > 0, fail-closed)
  usage / commit_report / reap ──► INSERT billing.usage_events ON CONFLICT DO NOTHING
    ──► billing.usage_events_settle() trigger (usage_daily → UPDATE activity_counters → leaf wallets)
    ──► mid-run balance_nanos <= 0 ──► Down::Cancel + cancel_lane_tree_on_exhaustion

Zero-idle workers + pure-RAM observability (§3):
  memory:ingest            : enqueue_turn ──► af.memory.ingest.wake + Notify ──► sleep_until_some(MIN(next_due))
  cron:timers              : every writer ──► af.timers.wake (on-demand ExpiryReaper/ApprovalSweep) ──► sleep_until_some(MIN(fire_at))
  checkpoint_maintenance   : mutations ──► af.checkpoint.maintenance.wake ──► lazy vault ──► sleep_until_some(MIN(next_due))
  otlp_export              : RAM spans/logs/metrics ONLY (0 DB, 0 NATS) ──► HTTP push otelcol:4318

Standard Clerk OAuth 2.0 CLI login on agentsfleet facade + single-source Clerk API keys (§4):
  CLI ──► GET /v1/auth/cli-config { issuer, client_id, app_url }
      ──► PKCE (127.0.0.1 callback) via app.agentsfleet.net/oauth/consent  [OR --no-open RFC 8628 via app.agentsfleet.net/oauth/device]
      ──► Clerk /oauth/token ──► OIDC id_token (aud == client_id) + rotating refresh_token (offline_access)
      ──► Direct Bearer id_token on /v1/* (JWKS verify + live Clerk scopes on oidc_subject); API keys `ak_` via Clerk Backend API behind `afd_auth` facade

Operations & workflows (§5 — simplified per owner ruling Dec 12, 2026):
  .github/workflows/*.yml ──► 1password/load-secrets-action (retired secrets stripped; kernel CI cached)
  playbooks/lib/platform_secret_sync.sh (posthog-analytics + all target)
  .agents/skills/setup-environment/SKILL.md (agent-runnable clean-DB priming)
```

## PR Intent & comprehension handshake

- **PR title (eventual):** refactor(daemon,auth,infra): direct billing, zero-idle workers, Clerk OAuth CLI, loops schema
- **Intent (one sentence):** `agentsfleetd` bills directly without reservation tables, runs zero idle background SQL queries (with zero database/NATS in OpenTelemetry Protocol (`OTLP`)), authenticates the CLI via standard Clerk OAuth 2.0 on the `agentsfleet` facade, and cleans up retired secrets and kernel CI caching without extra wrapper tooling.
- **Authoring handshake:** Indy approved all 6 areas (Dec 11, 2026): fix `PR` #908 coverage gaps, delete billing tranches/holds/settler with real Postgres 19 concurrency/latency proof, eliminate idle Postgres polling across `memory:ingest`/`cron:timers`/`checkpoint_maintenance`, rip database polling out of `otlp_export` completely (zero database, zero NATS; keep normal tracing spans on mutations), delete `identity.device_sessions` and `AUTH_SESSION_CODE_PEPPER` and migrate CLI login to standard Clerk OAuth 2.0 (`[identity] client_id`, 100% `app.agentsfleet.net` facade, user only receives their own live Clerk scopes), move `OIDC_ISSUER` to Tom's Obvious Minimal Language (`TOML`) and `POSTHOG_API_KEY` to admin vault, and unify deploys under `deploy/manifest.toml`, `scripts/env-ctl`, and `.github/actions/load-env-manifest`.
  ASSUMPTIONS I'M MAKING:
  1. Pre-launch zero-backward-compatibility (`.orly/LOCAL.md`) applies: deleted schema files, `/v1/auth/sessions*`, and `/v1/cli-credentials*` routes are removed cleanly in place with no compatibility aliases.
  2. *(Amended Dec 12, 2026 per owner data-model audit ruling)* `runner.decision_calls.reserved_nanos` was confirmed dead and dropped alongside dead columns/indexes and wide-table JSONB consolidations (`37a175b30e..3c3a589000`).
  3. Clerk Public OAuth Apps (`dev: Ky3rjdwV1MnwI7wU`, `prod: Kj9XtVqWFE7AqIU4`) carry zero `client_secret`, enforce `PKCE` (`S256`) + `RFC 8628` Device Grant, and route users through `app{-dev,}.agentsfleet.net/oauth/{consent,device}`.
- **Implementer handshake:** recorded in the Pull Request Session Notes at PLAN, before any edit (`SPEC-HANDSHAKE`).

## Implementing agent — read these first

1. `rustd/crates/daemon/afd_outbound/src/worker/mod.rs` — canonical zero-idle-poll worker pattern (`afd_bus::sleep_until_some`, boot subscription, gap recovery).
2. `rustd/crates/daemon/afd_billing/src/ledger/mod.rs` — existing `LedgerBiller` and direct wallet read seam.
3. `rustd/crates/daemon/afd_db/schema/20261108124610_billing_usage_daily.sql` — current `billing.settle_usage_events()` replaced by direct statement trigger.
4. `rustd/crates/daemon/afd_auth/src/authenticate.rs` — credential routing, JWKS verification for dashboard/CLI OIDC `id_token`s, and `ApiKeyVerifier` facade for Clerk `ak_` API keys.
5. `playbooks/lib/platform_secret_sync.sh` — existing 16 admin workspace vault bags and secret-handling discipline.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/done/M270_001_P1_API_CLI_DOCS_INFRA_OBS_UI_DIRECT_BILLING_ZERO_IDLE_ENV_CTL.md` | CREATE | Closed spec (all Dimensions `DONE`, rubric graded; moved from `active/` to `done/` under Indy's Dec 12 Option 1 ruling with `Orly-Override: spec.scope`) |
| `docs/architecture/data_model.html` | CREATE | Self-contained live-introspected Postgres 19 ER diagram and governance audit (57 tables across 9 schemas, 0 dead columns, 0 PK→FK drifts, 100% `Uuid7` and `TIMESTAMPTZ(3)`) per Indy's Dec 12 ruling (§6) |
| `public/openapi.json` | EDIT | Regenerate schema removing `/v1/auth/sessions*` and `/v1/cli-credentials*` and adding `GET /v1/auth/cli-config` (§4, §6) |
| `rustd/crates/daemon/afd_api_tenant/src/services/memory.rs` | EDIT | Extract inline `#[cfg(test)]` `DefaultPurgeStub` to `memory_tests.rs` (§1) |
| `rustd/crates/daemon/afd_api_tenant/src/services/memory_tests.rs` | CREATE | Holds `DefaultPurgeStub` test outside production coverage lines (§1) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/` | EDIT | Fix Model Context Protocol (`MCP`) `mod.rs`/`write.rs` coverage (§1); delete `session/` handlers and add `cli_config` handler (§4) |
| `rustd/crates/daemon/afd_api_ingress/src/handler/` | EDIT | Cover unconfigured Direct Message (`DM`), `workspace_active_fleets` error, `IssueComment::reply_number`, and `Ingest::Ignore` (§1) |
| `rustd/crates/daemon/afd_api/tests/app_ingress_route_dropped.rs` | EDIT | Cover `Ingest::Ignore` non-self-loop branch on App ingress (§1) |
| `rustd/crates/runner/afr_tools/src/` | EDIT | Cover `HttpMcpConnector` discovery and egress-error withholding (`backed/`, `error/`) (§1) |
| `rustd/crates/daemon/afd_db/schema/20261108124602_billing_usage_settlement_queue.sql` | DELETE | Remove `billing.usage_settlement_queue` table and enqueue trigger (§2) |
| `rustd/crates/daemon/afd_db/schema/20261108124604_billing_credit_tranches.sql` | DELETE | Remove `billing.credit_tranches` table (§2) |
| `rustd/crates/daemon/afd_db/schema/20261108124606_billing_credit_holds.sql` | DELETE | Remove `billing.credit_holds` table (§2) |
| `rustd/crates/daemon/afd_db/schema/20261108120700_identity_api_keys.sql` | DELETE | Remove local `identity.api_keys` table under Indy's Dec 12 Option A single-source Clerk API Keys ruling (§4, §6) |
| `rustd/crates/daemon/afd_db/schema/20261108120800_identity_cli_credentials.sql` | DELETE | Remove local `identity.cli_credentials` table under Indy's Dec 12 Option A pure OIDC CLI ruling (§4, §6) |
| `rustd/crates/daemon/afd_db/schema/20261108193100_identity_device_sessions.sql` | DELETE | Remove custom `identity.device_sessions` table (§4) |
| `rustd/crates/daemon/afd_db/` | EDIT | Drop `wallets.reserved_nanos`, restore `billing.usage_events_settle()` trigger, rename `exec.lanes` → `loops.threads` / `exec.attempts` → `loops.runs` / `fleet.approval_gates` → `fleet.approvals` / `fleet.durable_task*` → `fleet.tasks`, `fleet.task_items`, `fleet.task_inputs`, `fleet.task_commits`, merge `thread.*` into `loops.*`, consolidate wide tables into JSONB (`connector.mcp_servers`, `runner.runners`, `runner.decision_calls`, `runner.checkpoints`, `fleet.tasks`, `fleet.approvals`), drop dead columns & unused indexes, delete `ROLE_NAMED` FK exemptions (§2, §4, §6) |
| `rustd/crates/daemon/afd_db/src/migration.rs` | EDIT | Deregister deleted billing/session/patch slots and register renamed `loops_*` slots (§2, §4, §6) |
| `rustd/crates/daemon/afd_db/tests/integration_migrate/` | EDIT | Remove deleted table assertions, drop all 5 `ROLE_NAMED` exemptions, assert 9 owned schemas with `loops` (§2, §4, §6) |
| `rustd/crates/daemon/afd_billing/src/tranche/` | DELETE | Delete `TrancheBiller`, `TrancheConfig`, locks, and 7 SQL files (§2) |
| `rustd/crates/daemon/afd_billing/src/settler/` | DELETE | Delete 2-second async settler loop and SQL files (§2) |
| `rustd/crates/daemon/afd_billing/tests/credit_tranches/` | DELETE | Delete tranche/hold/settler tests (§2) |
| `rustd/crates/daemon/afd_billing/tests/integration_credit_tranches.rs` | DELETE | Delete tranche integration test entrypoint (§2) |
| `rustd/crates/daemon/afd_billing/` | EDIT | Simplify `Biller`, `Wallet`, `select_wallet.sql`, add 50-concurrent Postgres 19 direct-billing test (§2) |
| `rustd/crates/protocol/af_observability/` | EDIT | Remove 2 retired billing metrics (§2) and 5 database-polled model/schedule gauges (`models` snapshot + `scheduler::COUNTS`) (§3) |
| `rustd/crates/daemon/afd_bus/src/` | EDIT | Add `Subject::MemoryIngestWake` and `Subject::CheckpointMaintenanceWake` (§3) |
| `rustd/crates/daemon/afd_memory/` | EDIT | Replace 2s poll with `MemoryIngestWake` + `Notify` + `next_due.sql` + `sleep_until_some` (§3) |
| `rustd/crates/daemon/afd_cron/` | EDIT | Remove 30s cap, make `ExpiryReaper`/`ApprovalSweep` on-demand, emit tracing spans on schedule mutations, remove unused `health.sql` (§3) |
| `rustd/crates/daemon/afd_admin/` | EDIT | Add `tracing` dep, delete unused `Models::bounded`, emit in-process tracing spans on model catalogue mutations + test (§3) |
| `rustd/crates/daemon/afd_approval/` | EDIT | Export `GRANT_DECISION_WINDOW` and add `Inbox::next_expiring_gate` + SQL for on-demand `ApprovalSweep` (§3) |
| `rustd/crates/daemon/afd_runner/` | EDIT | Remove `credit_holds` updates from reap SQL (§2); support next-expiry query (§3); update `loops.*` schema/column names (§6) |
| `rustd/crates/daemon/afd_gateway/` | EDIT | Arm `ExpiryReaper` on connection open (§3); update `loops.*` schema/column names (§6) |
| `rustd/crates/daemon/afd_fleet/` | EDIT | Remove `credit_holds`/`reserved_nanos` SQL + `Biller` calls (§2); extract `report/ingest.rs` tests (§1); fix `waits::arm` wake, arm `ApprovalSweep`, wake `checkpoint_maintenance`, lazy vault open in `purge::run` (§3); update `loops.*` schema/column names (§6) |
| `rustd/crates/daemon/afd_fleet_lifecycle/` | EDIT | Publish `CheckpointMaintenanceWake` post-commit on fleet delete (§3); update `loops.*` schema/column names (§6) |
| `rustd/crates/daemon/afd_fleet_ops/` | EDIT | Update operator SQL statements to `loops.runs` (§6) |
| `rustd/crates/daemon/afd_outbound/` | EDIT | Update outbound delivery SQL statements to `loops.deliveries` (§6) |
| `rustd/crates/daemon/afd_turns/` | EDIT | Update turn/compaction/item SQL statements to `loops.*` (§6) |
| `rustd/crates/daemon/afd_ingress/Cargo.toml` | EDIT | Update comment from `thread.deliveries` to `loops.deliveries` (§6) |
| `rustd/crates/daemon/afd_connector/` | EDIT | Update connector references to `loops.*` (§6) |
| `rustd/crates/daemon/afd_api_runner/` | EDIT | Update runner handler SQL/doc references to `loops.*` (§6) |
| `rustd/crates/foundation/af_core/` | EDIT | Update lane/timer doc references to `loops.*` (§6) |
| `rustd/crates/protocol/af_wire/` | EDIT | Update wire doc references to `loops.*` (§6) |
| `rustd/crates/runner/afr_agent/` | EDIT | Update agent loop doc references to `loops.*` (§6) |
| `rustd/crates/runner/afr_engine_firecracker/src/test_util.rs` | EDIT | Rename Firecracker test host guard (`Lease` → `HostGuard`, `.lease` → `.guard`) per owner's Dec 12 `lease` removal ruling (§6) |
| `rustd/crates/runner/afr_supervisor/` | EDIT | Rename host-connection heartbeat wire/client types (`Up::Heartbeat`, `Down::HeartbeatAck`, `heartbeat_expires_at`, `HOST_HEARTBEAT_*`) per owner's Dec 12 `lease` removal ruling (§6) |
| `rustd/crates/runner/main/src/config/tuning/mod.rs` | EDIT | Rename host-heartbeat timing references per owner's Dec 12 `lease` removal ruling (§6) |
| `rustd/crates/runner/main/tests/recovery_process/main.rs` | EDIT | Update `afr_engine_firecracker::test_util::HostGuard` import and `.guard` access (§6) |
| `rustd/guffbolt/` | EDIT | Update example prompt from `exec.lanes` to `loops.threads` (§6) and sync PR #910 merge |
| `rustd/crates/e2e/af_e2e/` | EDIT | Remove `usage_settlement_queue` waits and `TrancheConfig` references (§2); update `loops.*` schema/column names (§6) |
| `rustd/crates/daemon/afd_state/` | EDIT | Replace `identity.api_keys` and `identity.cli_credentials` credential lookups with `select_user_tenant_by_subject.sql` (Indy's Dec 12 Option A single-source Clerk auth ruling) (§4, §6) |
| `rustd/crates/daemon/afd_tenant/` | EDIT | Delete `src/session/`, `src/sql/session/`, `src/cli_credential/`, `src/sql/apikey/`, `src/sql/cli_credential/`, and `tests/integration_device_flow*.rs`; delegate API keys to Clerk provider behind `afd_auth` facade (§4, §6) |
| `rustd/crates/daemon/afd_identity/` | EDIT | Verify Clerk OAuth `id_token` (`iss == issuer`, `aud == client_id`), implement `ClerkApiKeys` behind `afd_auth::api_key::ApiKeyVerifier` with Moka cache + invalidation epoch, and guard `ProviderCapabilities::evict` (§4, §6) |
| `rustd/crates/daemon/afd_auth/` | EDIT | Route OIDC session/CLI `id_token` (`aud == audience || aud == client_id`) and Clerk `ak_` API keys behind provider-agnostic `ApiKeyVerifier` enforcing user's exact live Clerk scopes (§4, §6) |
| `rustd/crates/daemon/afd_http/` | EDIT | Remove 5 `/v1/auth/sessions*` routes, `/v1/cli-credentials*`, and `DashboardClass`, register `GET /v1/auth/cli-config`, update `route_inventory.rs` and `route_meta_total.rs` (§4, §6) |
| `rustd/crates/daemon/afd_api_wire/` | EDIT | Remove device-session and CLI-credential wire types, add `CliConfigResponse` wire type (§4, §6) |
| `rustd/crates/daemon/afd_api_tenant/` | EDIT | Remove `/v1/auth/sessions*` and `/v1/cli-credentials*` handlers + `DeviceFlow` trait, add `GET /v1/auth/cli-config`, proxy `/v1/api-keys*` to Clerk API Keys (§4, §6) |
| `rustd/crates/daemon/afd_api_ingress/` | EDIT | Update `AuthRoute` match and evict live capability/API-key caches on signed `user.deleted` webhooks (§4, §6) |
| `rustd/crates/daemon/afd_api/` | EDIT | Update route/OpenAPI/billing/auth tests, add `PR` #908 coverage + `cli-config` / OIDC `id_token` / Clerk API key round-trip tests (§1, §2, §4, §6) |
| `rustd/Cargo.lock` | EDIT | Workspace dependency lockfile update (`afd_admin` tracing, `afd_memory` `afd_bus`, `afd_tenant` shear) (§3, §4) |
| `rustd/crates/daemon/main/src/serve/observations.rs` | DELETE | Remove database polling from `otlp_export` (§3) |
| `rustd/crates/daemon/main/Cargo.toml` | EDIT | Update `agentsfleetd` crate dependencies for config/telemetry cleanup (§3, §4) |
| `rustd/crates/daemon/main/src/` | EDIT | Remove `BILLING_SETTLER` (§2); wire zero-idle workers and drop `&Db` from `open_telemetry` (§3); delete `AUTH_SESSION_CODE_PEPPER` and `POSTHOG_API_KEY` env knobs, consolidate `agentsfleetd.toml` schema (`[server]`, `[identity] api`/`client_id`, `[database.migration]`, `[fleet.turns]`, `[runner.stream]`/`[runner.scheduling]`, `[telemetry]`), load `posthog-analytics` vault bag post-database, degrade `[checkpoint.storage]` when `PLATFORM_ADMIN_WORKSPACE_ID` unset (§4) |
| `rustd/crates/daemon/main/tests/` | EDIT | Update task inventory, telemetry boot, and preflight tests; add idle-daemon 10-second zero-query proof (§2, §3, §4) |
| `rustd/.config/nextest.toml` | EDIT | Remove `integration_credit_tranches`, register new exclusive concurrency/idle tests, and serialize `integration_hybrid*` across nextest processes via `memory-ingest` group (§2, §3, §6) |
| `ui/packages/app/` | EDIT | Delete custom `/cli-auth` ECDH pages, `lib/auth/cli-flow.ts`, `cli-loopback-store.ts`, fragment capture; add `/oauth/consent` (`useOAuthConsent`) and `/oauth/device` (`useOAuthDeviceVerification`) on `agentsfleet` facade + tests (§4) |
| `cli/` | EDIT | Delete custom ECDH `cli-flow.ts` and `login-callback-protocol.ts`; implement standard OAuth 2.0 `PKCE` (`S256`) loopback + `RFC 8628` Device Grant (`--no-open` pointing at `<app_url>/oauth/device`) calling `GET /v1/auth/cli-config`, persisting OIDC `id_token` + rotating `refresh_token` atomically under an exclusive refresh lock, and revoking via `/oauth/revoke` on logout + unit tests (§4, §6) |
| `deploy/fly/agentsfleetd-dev/agentsfleetd.toml` | EDIT | Add `[identity] issuer` and `client_id` for development (§4) |
| `deploy/fly/agentsfleetd-prod/agentsfleetd.toml` | EDIT | Add `[identity] issuer` and `client_id` for production (§4) |
| `deploy/local/` | EDIT | Remove `AUTH_SESSION_CODE_PEPPER` from `machine-env.sh` and local bootstrap (§4) |
| `deploy/self-host/` | EDIT | Remove `AUTH_SESSION_CODE_PEPPER` and add `OIDC_CLIENT_ID` in `compose.yaml` and `deployment.env.example` (§4) |
| `.agents/skills/setup-environment/SKILL.md` | CREATE | Concise user-facing environment setup skill replacing stateful bootstrap/env-ctl indirection per Indy's simplification ruling (§5) |
| `scripts/bench-sql.sh` | EDIT | Update SQL micro-benchmark queries to `loops.*`, `runner.connections`, `billing.usage_events`, and drop obsolete pre-M265 branch (§6) |
| `scripts/local-dev.sh` | EDIT | Remove `AUTH_SESSION_CODE_PEPPER` from local dev env setup (§4) |
| `scripts/local-dev-test.sh` | EDIT | Remove `AUTH_SESSION_CODE_PEPPER` test assertions (§4) |
| `.github/workflows/` | EDIT | Remove `OIDC_ISSUER`, `POSTHOG_API_KEY`, `AUTH_SESSION_CODE_PEPPER` pushes on official `1password/load-secrets-action`, sync `posthog-analytics` bag, deduplicate and cache `coverage-kernel` CI (§4, §5) |
| `.ast-grep/` | EDIT | Add `POSTHOG_API_KEY`, `OIDC_ISSUER`, `AUTH_SESSION_CODE_PEPPER` to `wf-retired-app-secrets.yml` (+ test); tighten `app-api-template`/`app-client-credential` rules (§4, §5) |
| `.orly/LOCAL.md` | EDIT | Remove deleted `afd_tenant/src/sql/session/` reference from Auth section (`CHR`) (§4, §6) |
| `.orly/orly.json` | EDIT | Remove `AUTH_SESSION_CODE_PEPPER` and `OIDC_ISSUER` from `burst.secrets` (§4) |
| `playbooks/PRIME.md` | EDIT | Document `posthog-analytics` bag in bootstrap/verify notes (§6) |
| `playbooks/SELF_HOST.md` | EDIT | Remove retired device-code pepper reference (§4, §6) |
| `playbooks/hosted/README.md` | EDIT | Point `Prime a clean database` at `.agents/skills/setup-environment/SKILL.md` and `platform_secret_sync.sh all` (§5, §6) |
| `playbooks/operations/recovery/README.md` | EDIT | Remove retired device-code pepper reference (§4, §6) |
| `playbooks/lib/platform_secret_sync.sh` | EDIT | Add `posthog-analytics` bag and `all` target preserving approval gates (§5; owner dropped `env-ctl` / `manifest.toml` indirection) |
| `playbooks/lib/platform_secret_sync_test.sh` | EDIT | Cover `posthog-analytics` bag in regression suite (§5) |
| `playbooks/operations/observability/assets/` | EDIT | Remove the 5 database-polled panels from `dashboard-models.json` and `dashboard-scheduler.json` (§3) |
| `playbooks/founding/01_bootstrap/001_playbook.md` | EDIT | Remove retired `auth-session-code-pepper` setup instructions (§4) |
| `playbooks/founding/02_preflight/001_playbook.md` | EDIT | Remove retired `auth-session-code-pepper` preflight docs (§4) |
| `playbooks/founding/02_preflight/02_credentials.sh` | EDIT | Remove retired `auth-session-code-pepper` vault checks (§4) |
| `playbooks/operations/admin_bootstrap/001_playbook.md` | EDIT | Document `posthog-analytics` bag and Clerk OAuth paths (§6) |
| `playbooks/operations/database_region_move/001_playbook.md` | EDIT | Steps 4–5: PlanetScale refuses custom `--inherited-roles`, so the migrator grants `api_runtime` and the API login sets its own bounds (§6) |
| `make/test-integration.mk` | EDIT | Pass `--all-features` to `_migrate-test-db` so `kernel-kvm` does not compile `agentsfleetd` twice under `llvm-cov` (§5) |
| `README.md` | EDIT | Sync merge of `origin/main` PR #910 (`28bf92b257`) with 0 diff against `origin/main` |
| `docs/` | EDIT | Update `AUTH.md`, `AUTH_DEVICE_LOGIN.md`, `development.md`, and `docs/architecture/{billing,concurrency,config_reference,data_flow,datastore_scaling,observability,postgres_schemas,scaling}.md` (§6) |

## Applicable Rules

- **`languages/rust.md`** — `ERR-RS`, `RS-FROM`, `RS-MAPERR`, `RS-SOURCE`.
- **`domains/sql.md`** — one-file-per-table in-place schema edits pre-launch, `Uuid7` identifiers, deterministic lock order (`ORDER BY`).
- **`domains/auth.md`** — never log/print/argv raw credentials; `op read` at runtime only; admin vault bags via `afd_vault::bag::Bag`; user only receives live Clerk scopes.
- **`domains/http.md` & `domains/http-surface.md`** — update `route_inventory.rs`, `route_meta_total.rs`, regenerate `public/openapi.json`.
- **`languages/typescript.md` & `languages/shell.md`** — strict types/lint in `cli/` and `ui/packages/app/`; Bash 3.2 (`SH-COMPAT`) in `platform_secret_sync.sh`.
- **`tests.md`** — `TCF`, `TEST-PARTIAL`.
- **`spec.md`** — `SPEC-BLAST`, `SPEC-INVARIANT`, `SPEC-DIM`, `SPEC-FAIL`, `SPEC-DECIDE`.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `make lint-all` (`clippy`, `ast-grep`, `oxlint`, `actionlint`, `shellcheck`, `check-playbooks`) | yes — Rust, TypeScript, SQL, workflows, shell | Update workflow `ast-grep` rules in lockstep; pin action Secure Hash Algorithm (`SHA`) commits; keep `platform_secret_sync_test.sh` green under `check-playbooks` |
| `make test-unit` and `make test-integration` | yes — Rust + CLI + App unit/integration suites | Update route/auth/billing/telemetry suites; add Postgres 19 concurrency, idle-daemon, and OAuth `PKCE`/device proofs |
| Rust patch coverage >= 98.00% (`scripts/rustd_coverage.py`) | yes — Rust diffs across daemon and runner | Put new tests in `*tests.rs` / `tests/` so stub code never counts as production lines |
| File & Function Length (file <= 350 lines, function <= 50, method <= 70) | yes — `cli/`, `ui/`, Rust workers | Split modules cleanly by subcommand and concern |
| `gitleaks detect --redact --no-banner` | yes — `agentsfleetd.toml`, workflows, and tests | Store only `op://` references and non-secret public `client_id` / `issuer` values |

## Prior-Art / Reference Implementations

- **Reference:** `rustd/crates/daemon/afd_outbound/src/worker/mod.rs` — zero-idle-poll worker pattern mirrored in §3.
- **Reference:** `/Users/kishore/Projects/oss/rs/codex/codex-rs/login/src/{server.rs,device_code_auth.rs}` — standard OAuth 2.0 `PKCE` loopback + `RFC 8628` Device Grant pattern mirrored in §4.
- **Reference:** `rustd/crates/daemon/main/src/plane/memory_key.rs` — `afd_vault::bag::Bag` admin workspace vault reader mirrored for `posthog-analytics` in §4.

## Sections (implementation slices)

### §1 — Close `PR` #908 Rust coverage gaps

Extract inline `#[cfg(test)]` stubs (`services/memory.rs:116-144`, `run/report/ingest.rs:112-139`) into sibling `*tests.rs` files, and cover the remaining `PR` #908 unhit production branches (`mention/mod.rs`, `app_route.rs`, `github/payload/mod.rs`, `mcp/mod.rs`, `mcp/write.rs`, `afr_tools/src/backed/mcp.rs`).

- **Dimension 1.1 (DONE)** — Empty-workspace Slack Direct Message (`DM`) skips channel hint and drops cleanly → Test `integration_slack_dm_unconfigured_skips_channel_hint` (integration): `DM` event in empty workspace returns `Outcome::Dropped("channel_not_configured")` without posting ephemeral hint.
- **Dimension 1.2 (DONE)** — `workspace_active_fleets` database failure during unconfigured channel hint degrades silently → Test `should_drop_cleanly_when_active_fleets_query_fails` (unit): injected database error returns `None` from `format_unconfigured_hint` without 500.
- **Dimension 1.3 (DONE)** — GitHub App ingress exercises `Ingest::Ignore` non-self-loop classification (`"repair_branch"`) and `issue_comment` extracts `reply_number` → Test `a_repair_branch_pull_request_is_dropped_by_classification` + `should_extract_issue_comment_reply_number` (unit/integration): asserts `"repair_branch"` drop and `Some(issue.number)`.
- **Dimension 1.4 (DONE)** — `PATCH /v1/workspaces/{id}/mcp-servers/{server_id}` omitting `secret_name`/`auth_header` (`NullablePatch::Absent`) preserves stored values → Test `mcp_settings_round_trip_with_versioned_edits_and_vault_references` (integration): partial `PATCH` leaves both fields intact.
- **Dimension 1.5 (DONE)** — `HttpMcpConnector` discovery and scrub-error withholding execute under test and inline stubs leave Linux Test Project Coverage (`LCOV`) production lines → Test `should_list_http_mcp_tools_and_withhold_on_scrub_error` (unit): stdio stub server lists tools via `list_tools`, scrub failure substitutes withholding message, `memory_tests.rs`/`ingest_tests.rs` exclude stubs.

### §2 — Replace credit tranches, holds, and async settler with direct atomic billing

Delete `billing.credit_tranches`, `billing.credit_holds`, `billing.usage_settlement_queue`, `billing.wallets.reserved_nanos`, `afd_billing/src/{tranche,settler}/`, `billing_settler` from `BACKGROUND_TASKS`, 6 `credit_holds` SQL references in `afd_fleet`/`afd_runner`, tranche TOML knobs, and the 2 retired billing metrics. Restore `LedgerBiller` (fail-closed `balance_nanos > 0` start gate; mid-run check after synchronous debit pushing `Down::Cancel` on exhaustion) and statement-level `billing.usage_events_settle()` trigger in strict Directed Acyclic Graph (`DAG`) lock order (`usage_daily` → `UPDATE`-first `fleet.activity_counters` taking zero `fleet.fleets` lock → leaf `billing.wallets` `ORDER BY tenant_id`).

- **Dimension 2.1 (DONE)** — Start gate refuses zero/negative balance and fails closed on database outage → Test `integration_ledger_biller_start_gate_refuses_exhausted_and_outage` (integration): `balance_nanos <= 0` returns `Funds::Short`; unreachable database refuses start.
- **Dimension 2.2 (DONE)** — 50 concurrent turn settlements + parallel starts + concurrent fleet delete on ONE tenant wallet conserve exact sum with 0 deadlocks and report real Postgres 19 latency → Test `integration_direct_billing_50_concurrent_deductions_and_deadlock_safety` (integration): `initial - sum(costs) == final`, 0 SQLSTATE `40P01` deadlocks; measured Postgres 19 latency `p50=18.66ms, p95=38.53ms, p99=40.52ms` (warm) / `p50=54.61ms, p95=187.33ms, p99=202.27ms` (cold).
- **Dimension 2.3 (DONE)** — Replayed `Up::UsageReport` or `commit_report` frames never double-deduct `billing.wallets` or double-count `billing.usage_daily` → Test `integration_replayed_usage_events_never_double_deduct` (integration): duplicate `(run_id, kind, seq)` causes 0 extra debit.
- **Dimension 2.4 (DONE)** — Mid-run exhaustion crossing `balance_nanos <= 0` stamps `exhausted_at`, triggers `Down::Cancel`, and refuses next start → Test `integration_midrun_soft_overdraft_cancels_and_refuses_next_start` (integration): soft overdraft records negative debt, cancels lane tree, refuses subsequent start.
- **Dimension 2.5 (DONE)** — `billing_settler` and tranche/hold tables are absent from booted daemon and migrated schema → Test `test_boot_to_ready_on_compose` + `integration_migrate_schema_excludes_tranches_and_holds` (integration): asserts absence in `BACKGROUND_TASKS` and `pg_tables`.

### §3 — Eliminate idle Postgres polling and strip database/NATS from observability

Mirror `afd_outbound/src/worker/mod.rs` across `memory:ingest` (`Subject::MemoryIngestWake` + `Notify` + `next_due.sql` + `sleep_until_some`), `cron:timers` (remove 30s `DEFAULT_MAX_POLL`, convert `ExpiryReaper` and `ApprovalSweep` to on-demand exact-deadline timers, fix `waits::arm` wake gap, publish wake on `release_failed_claim`), and `checkpoint_maintenance` (`Subject::CheckpointMaintenanceWake` + lazy `storage.session()` only after claiming non-empty purges + `MIN(next_due)` + `sleep_until_some`). Delete `main/src/serve/observations.rs`, remove `&Db` from `open_telemetry`/`sample_until_stopped`, delete the 5 database-polled gauges and 5 Grafana panels (`dashboard-models.json`, `dashboard-scheduler.json`) so `otlp_export` has zero database and zero NATS dependency, and emit normal in-process `tracing` spans on model catalogue and schedule mutations.

- **Dimension 3.1 (DONE)** — Idle daemon runs 0 background SQL queries over 10 seconds across EVERY task in `BACKGROUND_TASKS` (even with OTLP enabled) → Test `integration_idle_daemon_zero_background_queries` (integration): boot `agentsfleetd` against Compose Postgres with empty queues, wait 10s, assert 0 SQL executions from `memory:ingest`, `cron:timers`, `checkpoint_maintenance`, and `otlp_export`.
- **Dimension 3.2 (DONE)** — `memory:ingest` wakes cross-replica via NATS in < 200 ms, fires backoff retry at `next_attempt_at` without a 2s poll, and reclaims a crashed replica's 60s claim hold once → Test `integration_memory_ingest_nats_wake_backoff_and_claim_reclaim` (integration): proves < 200 ms pickup, exact backoff, and single claim reclaim.
- **Dimension 3.3 (DONE)** — `memory:ingest` recovers from a dropped NATS wake via `Received::Gap` → Test `integration_memory_ingest_recovers_on_nats_gap` (integration): direct row insert + `Subject::Gap` drains without polling.
- **Dimension 3.4 (DONE)** — Every `loops.timers` writer (including `WaitRecheck`, `ExpiryReaper` on runner connect, and `ApprovalSweep` on gate ask/question) wakes a sleeping `cron:timers` dispatcher immediately without a 30s cap → Test `integration_cron_timers_every_writer_wakes_immediately` (integration): every writer triggers < 200 ms pickup then returns to 0 queries.
- **Dimension 3.5 (DONE)** — `checkpoint_maintenance` runs 0 vault reads when idle and wakes on delete/abandon/rotate; `otlp_export` compiles with zero `&Db` and model/schedule mutations emit tracing spans → Test `integration_checkpoint_maintenance_wakes_on_orphan_and_skips_when_idle` + `catalogue_list_preserves_order_and_mutations_emit_tracing_events` + `integration_schedule_mutations_emit_tracing_events` (integration/unit): 0 idle queries/vault reads; spans captured in-process without DB polling.

### §4 — Standard Clerk OAuth 2.0 CLI login, single-source Clerk API keys, and daemon config cleanup

*(Amended Dec 12, 2026 per owner's Option A single-source Clerk ruling)* Move `OIDC_ISSUER` into `agentsfleetd.toml` (`[identity] issuer`) and add `[identity] client_id` (`dev: Ky3rjdwV1MnwI7wU`, `prod: Kj9XtVqWFE7AqIU4`). Delete `AUTH_SESSION_CODE_PEPPER`, `identity.device_sessions`, `identity.cli_credentials`, `identity.api_keys`, `afd_tenant/src/{session,cli_credential}/`, all 5 `/v1/auth/sessions*` routes, `/v1/cli-credentials*`, custom `/cli-auth` User Interface (`UI`), and browser/CLI ECDH + Advanced Encryption Standard in Galois/Counter Mode (`AES-GCM`) code. Add zero-DB `GET /v1/auth/cli-config` returning `{ issuer, client_id, app_url }`. Accept Clerk OAuth 2.0 `id_token` (`iss == issuer`, `aud == client_id`) directly as Bearer on tenant routes, verifying signature via `afd_identity` JWKS verifier and resolving **only the user's own live Clerk scopes** on `oidc_subject`; delegate account API keys (`ak_...`) to Clerk Backend API (`v1/api_keys`) behind the provider-agnostic `afd_auth::api_key::ApiKeyVerifier` facade with a 60-second Moka cache for live keys and immediate local eviction on revoke/delete/`user.deleted`. Build `/oauth/consent` (`useOAuthConsent`) and `/oauth/device` (`useOAuthDeviceVerification`) in `ui/packages/app` styled in the `agentsfleet` facade. Update `cli/` `agentsfleet login` to use standard OAuth 2.0 `PKCE` (`S256`) loopback on `127.0.0.1` (default) and `RFC 8628` Device Grant directing users to `<app_url>/oauth/device` (`--no-open`), storing OIDC `id_token` + rotating `refresh_token` (`offline_access`) in mode-`0600` `credentials.json` with transparent locked refresh and `/oauth/revoke` on logout. Move `POSTHOG_API_KEY` into `posthog-analytics` admin workspace vault bag loaded once post-database (silent degrade when absent) and degrade `[checkpoint.storage]` when `PLATFORM_ADMIN_WORKSPACE_ID` is unset.

- **Dimension 4.1 (DONE)** — `GET /v1/auth/cli-config` serves `{ issuer, client_id, app_url }` from `agentsfleetd.toml` without touching Postgres or requiring `OIDC_ISSUER` env → Test `integration_cli_config_serves_toml_identity_without_env` (integration): returns 200 JSON with configured `issuer`, `client_id`, `app_url`; fails closed (`503`) if `client_id` is unconfigured.
- **Dimension 4.2 (DONE)** — Tenant routes authenticate Clerk OAuth `id_token` (`aud == client_id`) and Clerk user API keys (`ak_...`) directly against live Clerk scopes while refusing wrong audience, tampered tokens, revoked keys, or deleted users → Test `integration_cli_oidc_and_clerk_api_keys_roundtrip` (integration): valid `id_token` and `ak_` API key authenticate under caller's live Clerk scopes; wrong `aud`, expired token (`UZ-AUTH-003`), revoked key, or deleted user (404 scopes) is refused (`401`/`403`).
- **Dimension 4.3 (DONE)** — `agentsfleet login` runs standard `PKCE` (`S256`) loopback and `--no-open` `RFC 8628` Device Grant pointing at `<app_url>/oauth/device`, rejecting mismatched `state`, refreshing expired tokens under an exclusive lock, and revoking `refresh_token` on logout → Test `cli_oauth_pkce_and_device_login_unit` + `token-refresh.unit.test.ts` (unit in `cli/test/`): proves `S256` challenge/verifier exchange, `state` mismatch refusal, `--no-open` polling + `<app_url>/oauth/device` URL, atomic locked OIDC `id_token`/`refresh_token` persistence, and `/oauth/revoke` (100.00% function/line coverage).
- **Dimension 4.4 (DONE)** — `/oauth/consent` and `/oauth/device` render inside `agentsfleet` facade via Clerk's `useOAuthConsent` / `useOAuthDeviceVerification` and handle denial/invalid code → Test `oauth_facade_routes_render_and_handle_denial` (unit in `ui/packages/app/tests/`): verifies allow, deny, and invalid device code states with zero Clerk Account Portal redirects (100% stmts/branch/funcs/lines across all 417 UI test files).
- **Dimension 4.5 (DONE)** — `posthog-analytics` loads from admin vault post-database and degrades silently on absent bag; `[checkpoint.storage]` degrades cleanly when `PLATFORM_ADMIN_WORKSPACE_ID` is unset → Test `integration_posthog_analytics_loads_from_admin_vault` + `should_degrade_checkpoint_storage_when_admin_workspace_unset` (integration/unit): valid bag enables client; absent/unset degrades without crash or secret leak.

### §5 — Workflow secret cleanup, `platform_secret_sync.sh` update, kernel CI speedup, and `setup-environment` skill

*(Ruling update Dec 12, 2026: Indy rejected the intermediate `deploy/manifest.toml`, `scripts/env-ctl`, `scripts/env_ctl/*`, `scripts/env_ctl_test.py`, and `.github/actions/load-env-manifest` wrapper layer as over-engineered slop; all ~1,000 lines were deleted in `3e5e99ad3`.)* Keep `.github/workflows/*.yml` directly on official `1password/load-secrets-action` with retired `AUTH_SESSION_CODE_PEPPER`, `OIDC_ISSUER`, and `POSTHOG_API_KEY` removed, add `posthog-analytics` bag and `all` target to `playbooks/lib/platform_secret_sync.sh` (preserving approval gates), deduplicate and cache `coverage-kernel` CI builds (`test-integration-rustd.yml`, `make/test-integration.mk`), and ship `.agents/skills/setup-environment/SKILL.md` for clean-DB priming.

- **Dimension 5.1 (DONE)** — Retired secrets (`OIDC_ISSUER`, `POSTHOG_API_KEY`, `AUTH_SESSION_CODE_PEPPER`) removed from workflows and enforced by `wf-retired-app-secrets.yml` → Verified by `make lint-source` (`ast-grep` 57/57) and `make check-gh-actions-valid` (`actionlint`).
- **Dimension 5.2 (DONE)** — `playbooks/lib/platform_secret_sync.sh` adds `posthog-analytics` bag and `all` target while preserving approval gates and zero secret leakage → Verified by `make check-playbooks` (`28 pass`).
- **Dimension 5.3 (DONE)** — `setup-environment` skill replaces manual 14-step clean-DB priming without extra Python wrappers → Verified by `.agents/skills/setup-environment/SKILL.md`, `playbooks/hosted/README.md`, and `orly doctor`.
- **Dimension 5.4 (DONE)** — `coverage-kernel` and `coverage-kernel-kvm` CI jobs deduplicate build prep, cache instrumented deps, and pass `--all-features` to `_migrate-test-db` → Verified by `make check-gh-actions-valid` (`actionlint`).
- **Dimension 5.5 (DONE)** — Over-engineered `deploy/manifest.toml`, `scripts/env-ctl`, `scripts/env_ctl/*`, `scripts/env_ctl_test.py`, and `.github/actions/load-env-manifest` deleted per owner ruling (quoted in Discovery) → Verified by `git status` and `make lint-all`.

### §6 — Architecture docs, OpenAPI, dead-code sweep, and full verification gates

Regenerate `public/openapi.json`, update architecture docs, `docs/AUTH.md`, `docs/AUTH_DEVICE_LOGIN.md`, and playbooks, run Dead Code Sweep, and pass every repository gate.

- **Dimension 6.1 (DONE)** — Zero stale references to deleted billing, OTLP DB-polled gauges, `device_sessions`, or `AUTH_SESSION_CODE_PEPPER` remain outside `docs/v2/`, `docs/reviews/`, and retired-secret lint rules → Test `dead_code_sweep`: `git grep -n -w` returns 0 unexpected hits.
- **Dimension 6.2 (DONE)** — Full repository lint, unit, integration, version, and >= 98.00% Rust patch coverage gates pass → Verified at `cbf9d0e6a`: `make check-version`, `make lint-all`, `make test-unit`, sharded `make test-integration RUSTD_COVERAGE=1` (`98.18%` true `HEAD` patch coverage; `98.34%` global), and `gitleaks detect --redact --no-banner` all exit 0.

## Interfaces

- **`afd_billing::biller::Biller`**: `check(&self, ask: &Ask) -> Result<Funds>` and `balance(&self, payer: &Account) -> Result<Balance>` only.
- **HTTP routes**: delete all 5 custom session routes (`POST /v1/auth/sessions`, `DELETE /v1/auth/sessions`, `GET /v1/auth/sessions/{session_id}`, `PATCH /v1/auth/sessions/{session_id}/approve`, `POST /v1/auth/sessions/{session_id}/verify`) and `POST/DELETE /v1/cli-credentials`; add `GET /v1/auth/cli-config` (`Guard::Open`) returning `{ "issuer": "...", "client_id": "...", "app_url": "..." }`; tenant routes accept Clerk dashboard session JWT (`aud == audience`), Clerk CLI OAuth `id_token` (`aud == client_id`), or Clerk user API key (`ak_...`), while `/v1/api-keys*` proxies to Clerk API Keys behind `afd_auth::api_key::ApiKeyVerifier`.
- **`agentsfleetd.toml` schema consolidation**: folds `[api]` into `[server]`, `[turns]` into `[fleet.turns]`, `[runners]` into `[runner.scheduling]`, `[telemetry.otlp]` into `[telemetry]`, and consolidates `[database.migration]` and `[identity]` (`issuer`, `client_id`, `api`, `audience`).
- **UI routes**: `/oauth/consent` and `/oauth/device` under `ui/packages/app/app/` (replaces `/cli-auth`).
- **NATS subjects**: adds `MemoryIngestWake` (`af.memory.ingest.wake`) and `CheckpointMaintenanceWake` (`af.checkpoint.maintenance.wake`); **zero** NATS subjects in observability.
- **Admin vault bag `posthog-analytics`**: `{"api_key": "..."}`.
- **Admin vault sync & priming**: `ENV=<dev|prod> ./playbooks/lib/platform_secret_sync.sh all` plus `.agents/skills/setup-environment/SKILL.md`.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Start gate database outage | failure | Postgres unreachable at assign | Fail-closed (`OnFault::Retry`); never admits unbounded run | `integration_ledger_biller_start_gate_refuses_exhausted_and_outage` |
| 50-way single-tenant wallet contention | capacity | 50 parallel settlements + fleet delete hit one tenant | Queue on `billing.wallets` leaf lock; 0 deadlocks, exact sum conserved | `integration_direct_billing_50_concurrent_deductions_and_deadlock_safety` |
| Replayed usage/report frame | failure | Retry replays `(run_id, kind, seq)` | `ON CONFLICT DO NOTHING` omits row from `inserted`; 0 double-debit | `integration_replayed_usage_events_never_double_deduct` |
| Parallel soft overdraft | capacity | Concurrent starts pass `balance_nanos > 0` before debit | Negative debt recorded, `Down::Cancel` cancels tree, next start refused | `integration_midrun_soft_overdraft_cancels_and_refuses_next_start` |
| Dropped NATS wake on `memory:ingest` | failure | Transient bus disconnect or publish error | `afd_bus` delivers `Received::Gap`; worker drains without 2s poll | `integration_memory_ingest_recovers_on_nats_gap` |
| Forged/wrong-audience OAuth `id_token` | security | Token minted for wrong `aud` or tampered signature | JWKS verifier rejects with `401`; deleted user resolves 0 scopes (`403`) | `integration_cli_oidc_and_clerk_api_keys_roundtrip` |
| OAuth `state` mismatch or user denial | security | CSRF callback or user clicks Deny on `/oauth/consent` | CLI aborts login without saving credentials; UI shows denied state | `cli_oauth_pkce_and_device_login_unit` |
| Clean-wipe boot without admin workspace | failure | `PLATFORM_ADMIN_WORKSPACE_ID` unset before first signup | `[checkpoint.storage]` and `posthog-analytics` degrade cleanly; `/readyz` 200 | `should_degrade_checkpoint_storage_when_admin_workspace_unset` |
| Retired workflow secret reintroduced | security | `OIDC_ISSUER`, `POSTHOG_API_KEY`, or `AUTH_SESSION_CODE_PEPPER` pushed in `.github/workflows/*.yml` | `ast-grep` rule `wf-retired-app-secrets` fails lint before merge | `make lint-source` |

## Invariants

1. `billing.wallets` is strictly a leaf lock (`ORDER BY tenant_id`, out-degree 0) and `fleet.activity_counters` updates existing rows first (zero `fleet.fleets` lock) — enforced in `20261108124610_billing_usage_daily.sql` and `20261108123000_fleet_activity_counters.sql`, proven by `integration_direct_billing_50_concurrent_deductions_and_deadlock_safety`.
2. Replayed usage events never double-debit — enforced by `UNIQUE (run_id, kind, seq)` + `NEW TABLE AS inserted`, proven by `integration_replayed_usage_events_never_double_deduct`.
3. Zero idle background SQL polling across EVERY task in `BACKGROUND_TASKS`, and `otlp_export` compiles with zero `&Db` and zero NATS — enforced by Rust types (`open_telemetry` takes no `&Db` or `&Bus`) and `afd_bus::sleep_until_some`, proven by `integration_idle_daemon_zero_background_queries`.
4. CLI login and API keys never widen user scopes — `id_token` and Clerk `ak_` API keys prove identity only, and every request resolves live Clerk `public_metadata.scopes` on `oidc_subject`, proven by `integration_cli_oidc_and_clerk_api_keys_roundtrip`.
5. Zero raw secrets in `platform_secret_sync.sh` stdout/argv and zero retired app secrets in GitHub workflows — proven by `platform_secret_sync_test.sh` (`28 pass`) and `wf-retired-app-secrets.yml` (`ast-grep` 57/57).

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `agentsfleet_billing_tranche_replenishments_total`, `agentsfleet_billing_settler_lag_seconds` | operator | **DELETED** (§2) | none | N/A | `dead_code_sweep` |
| `agentsfleet_model_limit_tokens`, `agentsfleet_model_route_capability`, `agentsfleet_model_catalog_snapshot_age_seconds`, `agentsfleet_model_catalog_clipped`, `agentsfleet_schedules` | operator | **DELETED** (§3 — zero database/NATS in OTLP) | none | N/A | `dead_code_sweep` |
| `model_catalogue_mutated`, `schedule_mutated` (in-process `tracing` spans/events) | operator | Platform model or schedule created/updated/deleted | `action`, `provider`, `model` / `schedule_state` | Never logs secrets or raw prompts | `catalogue_list_preserves_order_and_mutations_emit_tracing_events`, `integration_schedule_mutations_emit_tracing_events` |
| `posthog_analytics_bag_unusable` (warn log) | operator | `posthog-analytics` vault bag malformed/unreadable at boot | `bag_name`, `error_code`, `reason` | Never logs raw `api_key` | `integration_posthog_analytics_loads_from_admin_vault` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | `PR` #908 coverage gaps closed and Rust patch >= 98.00% (§1) | `make test-integration RUSTD_COVERAGE=1` | patch >= 98.00% | P0 | ✅ `cbf9d0e6a` local 8-shard: `98.34%` global, `99.97%` `guffbolt`, `100.00%` `guffbolt-ai`, `98.18%` true `HEAD` patch `1023/1042`; CI `coverage-merge` verifies final `HEAD` unified Linux+macOS patch >= `98.00%` |
| R2 | 50 concurrent direct wallet deductions conserve sum, 0 deadlocks, 0 double-charges, latency reported (§2) | `cargo nextest run --manifest-path rustd/Cargo.toml --all-features -p afd_billing integration_direct_billing` | exit 0 | P0 | ✅ `dd5ed4b9f`: `4 passed; 0 failed` (`afd_billing::integration_direct_billing`); `0` deadlocks, exact balance conserved |
| R3 | Idle daemon executes 0 background Postgres queries over 10s (with OTLP enabled, `billing_settler` gone) (§2, §3) | `cargo nextest run --manifest-path rustd/Cargo.toml --all-features -p agentsfleetd integration_idle_daemon` | exit 0 | P0 | ✅ `dd5ed4b9f`: 0 background queries over 10s; `billing_settler` absent from `BACKGROUND_TASKS` |
| R4 | `memory:ingest`, `cron:timers`, and `checkpoint_maintenance` wake without idle polling (§3) | `cargo nextest run --manifest-path rustd/Cargo.toml --all-features integration_memory_ingest_nats_wake integration_cron_timers_every_writer integration_checkpoint_maintenance_wakes` | exit 0 | P0 | ✅ `dd5ed4b9f`: wake, backoff, gap recovery, lazy-vault, and concurrent system-timer arming fencing proofs green |
| R5 | Standard Clerk OAuth 2.0 CLI login (`PKCE` + Device Grant on `app.agentsfleet.net` facade), `OIDC_ISSUER` TOML, `posthog-analytics` vault bag (§4) | `make test-unit` | exit 0 | P0 | ✅ `dd5ed4b9f`: `app` 100%, `website` 100%, `design-system` 100%, `cli` 2,284 pass 100.00%, `integration_cli_oauth_and_vault` green |
| R6 | Playbooks (`platform_secret_sync.sh` + `posthog-analytics` bag) and GitHub Actions (`actionlint` + retired-secret rules) pass (§5; `env-ctl`/`manifest.toml` removed per Indy's Dec 12 ruling) | `make check-playbooks && make check-gh-actions-valid` | exit 0 | P0 | ✅ `dd5ed4b9f`: `playbooks` 28 pass; `gh-actions` actionlint + `ast-grep` 57/57 green |
| R7 | Zero deleted billing, OTLP-DB-gauge, `device_sessions`, or `AUTH_SESSION_CODE_PEPPER` symbols remain (§6) | `git grep -n -w -E 'credit_tranches\|credit_holds\|usage_settlement_queue\|billing_settler\|TrancheBiller\|device_sessions\|AUTH_SESSION_CODE_PEPPER\|agentsfleet_schedules' -- ':!docs/v2/**' ':!docs/reviews/**' ':!.ast-grep/**'` | exit 1 (0 matches) | P0 | ✅ `ZERO_UNEXPECTED_HITS` |
| S1 | Declared lint gate green | `make lint-all` | exit 0 | P0 | ✅ `dd5ed4b9f`: `✓ All lint checks passed` |
| S2 | Declared unit test gate green | `make test-unit` | exit 0 | P0 | ✅ `dd5ed4b9f`: `6,625` Rust unit tests (`daemon-libs` 3,557 + `daemon` 263 + `runner` 2,805) + all 4 TS 100% coverage suites green |
| S3 | Declared integration test gate green | `make test-integration` | exit 0 | P0 | ✅ `1,781/1,784` on `dd5ed4b9f` → `35/35` fixed + `afd_memory` + `3/3` exclusive green after fixing 2 stale test schema strings & serializing `integration_hybrid*`; `orly gate pr` verifies full `make test-integration` on final `HEAD` |
| S4 | Version consistency green | `make check-version` | exit 0 | P0 | ✅ `✓ all versions match 0.110.0` |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | ✅ `no leaks found` |

## Dead Code Sweep

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| `credit_tranches` / `credit_holds` / `usage_settlement_queue` / `billing_settler` / `TrancheBiller` | `git grep -n -w -E 'credit_tranches\|credit_holds\|usage_settlement_queue\|billing_settler\|TrancheBiller' -- ':!docs/v2/**'` | no output |
| `device_sessions` / `AUTH_SESSION_CODE_PEPPER` | `git grep -n -w -E 'device_sessions\|AUTH_SESSION_CODE_PEPPER' -- ':!docs/v2/**'` | no output |
| `agentsfleet_model_limit_tokens` / `agentsfleet_model_route_capability` / `agentsfleet_model_catalog_snapshot_age_seconds` / `agentsfleet_model_catalog_clipped` / `agentsfleet_schedules` | `git grep -n -w -E 'agentsfleet_model_limit_tokens\|agentsfleet_model_route_capability\|agentsfleet_model_catalog_snapshot_age_seconds\|agentsfleet_model_catalog_clipped\|agentsfleet_schedules' -- ':!docs/v2/**'` | no output |

## Out of Scope

- Companion `~/Projects/docs` updates (committed on its own branch after this `PR` merges per `.orly/LOCAL.md`).

---

## Product Clarity (authoring record)

1. **Successful user moment** — A developer runs `agentsfleet login`, approves cleanly on `https://app.agentsfleet.net/oauth/consent` (or `/oauth/device` over Secure Shell (`SSH`)), and gets a scoped `afc_` credential; an operator runs the `setup-environment` skill over `scripts/env-ctl` and sees 0 idle Postgres queries/min at rest with instant atomic billing.
2. **Preserved user behaviour** — `BillingResponse` HTTP shape, negative debt rendering, mid-run balance cancellation, `afc_` durable credentials with live Clerk scope resolution, scheduled fleet runs, memory ingest, and checkpoint garbage collection keep working unchanged.
3. **Optimal-way check** — Deleting custom reservation tables, DB-polled OTLP gauges, and custom ECDH device sessions in favor of `LedgerBiller`, `afd_bus::sleep_until_some`, standard Clerk OAuth 2.0, and stdlib Python `tomllib` removes complexity rather than adding layers.
4. **Rebuild-vs-iterate** — Net-negative teardown + surgical standard replacement.
5. **What we build** — Direct `billing.usage_events_settle()` trigger, wake-plus-deadline workers, pure-RAM OTLP, Clerk OAuth 2.0 `PKCE` + `RFC 8628` on `app.agentsfleet.net/oauth/{consent,device}`, `posthog-analytics` vault bag, and `deploy/manifest.toml` + `scripts/env-ctl` + `.github/actions/load-env-manifest`.
6. **What we do NOT build** — No `secrets.toml`, no new hold table, no DB or NATS dependency in observability, no custom ECDH/pepper crypto, and no third-party Python dependencies.
7. **Fit with existing features** — Reuses `afd_outbound` zero-idle pattern, `afd_identity` JWKS verifier, `POST /v1/cli-credentials`, `@clerk/nextjs` `useOAuthConsent`/`useOAuthDeviceVerification`, and `agentsfleetd.toml` precedence.
8. **Surface order** — Backend/daemon → UI facade routes & CLI login → operator `env-ctl` & workflows.
9. **Dashboard restraint** — Retire 7 unnecessary Prometheus gauges (2 billing + 5 DB-polled) and 5 Grafana panels.
10. **Confused-user next step** — Run `scripts/env-ctl check --env <dev|prod|local>` for deploy drift or `agentsfleet login --no-open` for headless terminals.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** 6 sequential Sections (§1 coverage → §2 billing → §3 zero-idle & pure-RAM OTLP → §4 Clerk OAuth CLI & config → §5 `manifest.toml` & `env-ctl` → §6 docs & gates).
- **Alternatives considered:**
  - *Keep OTLP DB gauges with NATS invalidation* — rejected by Indy: observability must have zero database and zero NATS dependency.
  - *Keep custom `device_sessions` with plain SHA-256* — rejected by Indy: adopt standard Clerk OAuth 2.0 (`PKCE` + `RFC 8628`) on the `agentsfleet` facade now.
  - *Build `env-ctl` in Bash* — rejected: Bash 3.2 lacks TOML parsing whereas repository scripts already use Python 3.14 stdlib `tomllib`.
- **Patch-vs-refactor verdict:** a **refactor** (major net deletion across SQL, Rust, TypeScript, and YAML).

## Discovery (consult log)

- **Consults** — All Stop-Trigger rulings recorded via `orly note` below (Dec 11, 2026):
  - Billing teardown & soft overdraft approved; `[checkpoint.storage]` graceful degrade approved; public `OIDC_ISSUER` URLs (`dev: winning-wombat-65.clerk.accounts.dev`, `prod: clerk.agentsfleet.net`) approved; Clerk Public OAuth Apps (`dev: Ky3rjdwV1MnwI7wU`, `prod: Kj9XtVqWFE7AqIU4`) created under `[identity] client_id`; OTLP Option A (zero DB, zero NATS) approved; `scripts/env-ctl`, `deploy/manifest.toml`, `.github/actions/load-env-manifest`, and workflow/`ast-grep` edits approved.
- **Model reviews** — Independent `orly-standards-reviewer`, Gemini 4 Neon (`gemini-4-neon-xhigh`), rounds #1–#18 (20 passes `5efd00e0`..`cbde398f`): 340 findings, 340 fixed, 0 declined; Independent pre-landing Gstack code review, Gemini 4 Neon (`gemini-4-neon-xhigh`), rounds #1–#16 (`2dc0d0c3`..`1e86e4b6`): 62 findings (23 critical, 39 informational), 60 fixed, 2 informational declined (`a2aacf8c` info #4 pre-existing `acquireCredentialsLock` bounded retry note already guarded by `MAX_LOCK_ATTEMPTS = 500`; `427238d4` info #1 theoretical Moka >4,096 concurrent-eviction post-unlink listener window accepted as negligible residual risk); Adversarial chaos review, Gemini 4 Neon (`gemini-4-neon-xhigh`), 2 passes (`195002a6`, `a413d0de`): 17 findings, 17 fixed, 0 declined; external Elephant-Goldfish Model (`EGM`) review: not run (no external model invoked).
- **Open blockers** — Operator one-time Clerk Dashboard step before live dev/prod API key & CLI smoke: enable **Configure → API Keys** (User API keys) on both dev and prod Clerk instances (backs `ak_...` keys) and set **Configure → Paths → OAuth consent** and **Device verification** URLs on prod to `https://app.agentsfleet.net/oauth/{consent,device}` (already set on dev).
- **Deferrals and transfers** — none; Indy's Dec 12 data-model review findings (single-source Clerk API keys + pure OIDC CLI auth removing `identity.api_keys` and `identity.cli_credentials`, `fleet.approvals`, `fleet.tasks`/`task_*`, `idempotency_key` on `loops.items`/`loops.run_web_calls`, JSONB consolidations across `mcp_servers`/`runners`/`decision_calls`/`checkpoints`/`tasks`, dead column/index drops, 256-bit OAuth nonce entropy, and committed `docs/architecture/data_model.html`) all landed in this PR. Merge remains strictly held until Indy returns to eyeball and merge.
- > Owner (Indy, Dec 12, 2026: 07:18 AM IST (01:48 AM UTC)): "I asked you to do in this PR after you finish the M270... And regenerate the model. also when you rename think on the area of audit you produced to make it simpler before the data_model.html is produced and indy eyeballs. So you fix first and audit again, then create a data_model" [trigger: rustd/crates/daemon/afd_db/schema/] — context: Rename exec.lanes -> loops.threads, exec.attempts -> loops.runs, merge thread.* into loops.*, eliminate all 5 ROLE_NAMED FK exemptions, drop dead/redundant columns and patch migrations, re-audit live Postgres 19, and regenerate data_model.html inside M270
- > Owner (Indy, Dec 12, 2026: 07:52 AM IST (02:22 AM UTC)): "yes lets go with loops sin e we are accomplished loops here and the primitives to accomplish a loop are threads, mesages and so on." [trigger: rustd/crates/daemon/afd_db/schema/] — context: Selected `loops` as the unified 9th schema consolidating `exec.*` and `thread.*` into 11 tables (`loops.{threads,runs,inbox,messages,items,run_web_calls,timers,compactions,deliveries,replay_receipts,subagent_roles}`)
- > Owner (Indy, Dec 11, 2026: 07:14 PM IST (01:44 PM UTC)): "1. Billing schema - signed off, approved for deletion" [trigger: rustd/crates/daemon/afd_db/schema/] — context: Delete credit_tranches, credit_holds, usage_settlement_queue, wallets.reserved_nanos, billing_settler
- > Owner (Indy, Dec 11, 2026: 07:14 PM IST (01:44 PM UTC)): "I want to go with this approach option 2. name this client_id B. Authorized. The user must only get access to the scope access they have." [trigger: rustd/crates/daemon/afd_auth/] — context: Delete identity.device_sessions and AUTH_SESSION_CODE_PEPPER; replace custom ECDH with standard Clerk OAuth 2.0 PKCE and RFC 8628 on app.agentsfleet.net facade
- > Owner (Indy, Dec 11, 2026: 07:14 PM IST (01:44 PM UTC)): "3. Signed off approved. 4. Signed off approved. 2, Yes fold go ahead for all." [trigger: .github/workflows/] — context: Degrade checkpoint.storage when admin workspace unset, OIDC_ISSUER in TOML, workflow and ast-grep updates
- > Owner (Indy, Dec 11, 2026: 07:14 PM IST (01:44 PM UTC)): "OTLP Option A go ahead. Ensure observability has no relevance to the database or NAT (zero nada) crap" [trigger: playbooks/operations/observability/] — context: Delete observations.rs and 5 DB-polled OTLP gauges/panels; zero DB and zero NATS in observability; emit tracing spans on mutations
- > Owner (Indy, Dec 11, 2026: 11:25 PM IST (05:55 PM UTC)): "even a md file will do as a skill. whydo you have bootstrap.py and so on? it keep it simple" [trigger: scripts/env_ctl/] — context: Delete bootstrap.py state machine and ship concise .agents/skills/setup-environment/SKILL.md
- > Owner (Indy, Dec 12, 2026: 12:00 AM IST (Dec 11, 2026: 06:30 PM UTC)): "I dont understand why you have env_ctl, manifest.py ops.py, env_ctl_test.py stupid crap, and a typed toml file? stupid ... crap ... slop ... cut the crap and slop" [trigger: scripts/env_ctl/] — context: Deleted deploy/manifest.toml, scripts/env-ctl, scripts/env_ctl/*, scripts/env_ctl_test.py, and .github/actions/load-env-manifest; restored official 1password/load-secrets-action in workflows and playbooks/lib/platform_secret_sync.sh with posthog-analytics + all target
- > Owner (Indy, Dec 11, 2026: 11:58 PM IST (06:28 PM UTC)): "i think hold off on the merge, since indy needs to review the data model audit and ask for changes in my morning." — context: Open ready-for-review PR, get CI and Greptile green, hold merge for morning data model review and any schema naming follow-ups (including exec.lanes rename)
- > Owner (Indy, Dec 11, 2026: 11:45 PM IST (06:15 PM UTC)): "Also if you are done with all the dimensions in your milestone then move it to docs/v2/done.." — context: Move closed M270_001 spec to docs/v2/done/ alongside Notion Sessions handoff
- > Owner (Indy, Dec 12, 2026: 08:23 AM IST (02:53 AM UTC)): "You can push the PR, and babysit, but hold the merge untill indy gives review on data_model.html?" — context: Explicit authorization to push feat/m270-direct-billing-zero-idle-env-ctl, open ready-for-review PR, and babysit CI + Greptile to green while holding merge pending Indy's review of data_model.html
- > Owner (Indy, Dec 12, 2026: 09:04 AM IST (03:34 AM UTC)): "also confirm that there is no term like lease any where? other than docs/ do the lease change" — context: Rename runner.connections.lease_expires_at -> heartbeat_expires_at, lease_reaper -> expiry_reaper, Up::LeaseHeartbeat/Down::LeaseAck -> Up::Heartbeat/Down::HeartbeatAck, HOST_LEASE_* -> HOST_HEARTBEAT_*, and eliminate all remaining non-release lease identifiers across live code/schema/wire/OpenAPI and refresh data_model.html
- > Owner (Indy, Dec 12, 2026: 12:36 PM IST (07:06 AM UTC)): "1. identity.api_keys: Option A since this give me an opportunity to swap ... 2. just commit now. no script needed ... 1. a) we go with fleet.tasks 2. yes review them for completeness if not keep them in active 3. no merge, since i have reviewed and given you feedback on the data_model.html. I will review on the commit you push." [trigger: rustd/crates/daemon/afd_auth/] — context: Folded single-source Clerk Option A (delete identity.api_keys and identity.cli_credentials; Clerk user API keys ak_ behind afd_auth facade + pure OIDC CLI id_token with rotating refresh_token), fleet.approvals, fleet.tasks/task_*, JSONB consolidations, dead drops, 256-bit OAuth nonces, and committed docs/architecture/data_model.html (no generator script in scripts/) into M270; kept 5 older incomplete active specs in docs/v2/active/; strictly hold merge for Indy's review on pushed commit
- > Owner (Indy, Dec 12, 2026: 05:35 PM IST (12:05 PM UTC)): "yes rename it." [trigger: rustd/crates/daemon/afd_db/schema/] — context: Renamed `effect_key` -> `idempotency_key` (and `idx_*_effect_key` -> `idx_*_idempotency_key`) on `loops.items` and `loops.run_web_calls`, re-migrated live Postgres 19, and refreshed `docs/architecture/data_model.html`
- > Owner (Indy, Dec 12, 2026: 06:23 PM IST (12:53 PM UTC)): "Option 1" — context: Explicitly authorized `orly override spec.scope` to move finished `M270_001` to `docs/v2/done/` with `Status: DONE` while the 5 older incomplete specs remain in `docs/v2/active/` (working around `orly` `spec_lint.ts:120`)
- > Owner (Indy, Dec 12, 2026: 06:31 PM IST (01:01 PM UTC)): "Option 1 — move finished M270_001 to docs/v2/done/ while 5 older incomplete specs remain in docs/v2/active/" [trigger: docs/v*/done/**]
