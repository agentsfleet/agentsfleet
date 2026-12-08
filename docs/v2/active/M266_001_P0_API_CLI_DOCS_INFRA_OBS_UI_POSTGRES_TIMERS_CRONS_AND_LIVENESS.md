<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M266_001: PostgreSQL timers, native crons, and daemon liveness

**Prototype:** v2.0.0

**Milestone:** M266

**Workstream:** 001

**Date:** Dec 07, 2026

**Status:** IN_PROGRESS

**Priority:** P0, closes ten daemon stranding and pool-deadlock defects and retires external QStash scheduling before scaling to thousands of fleets

**Categories:** API, CLI, DOCS, INFRA, OBS, UI

**Batch:** B1, foundation workstream that unblocks M266_002, M266_003, and M266_004

**Depends on:** none

**Provenance:** Large Language Model (LLM) drafted (gemini-3-pro, Dec 07, 2026), grounded in the runtime and core domain audits against `main` (`9b5221cd4`)

**Canonical architecture:** `docs/architecture/run_flow.md` (`## How it behaves`), `docs/architecture/scaling.md` (`## How it behaves`), `docs/architecture/datastore_scaling.md` (`## How it behaves`), `docs/architecture/thread_model.md` (`## How it behaves`)

---

## Overview

**Goal (testable):** Fleets sleep and wake durably via PostgreSQL `thread.timers` with jittered native crons, safe failover across replicas, and lock-compatible runner renewals.

**Problem:** Source inspection of `agentsfleetd` exposes four operational and scaling failures:
1. Agents lack sub-minute one-shot timers with early-cancel rules, forcing shell sleep loops or synchronous polling while holding billed runner slots.
2. External Upstash QStash adds a second distributed store with 10-second HTTP call budgets and no background sync recovery. It lacks fire jitter, iteration caps, task-scoped auto-cancel, and enforced `FleetCapReached` limits.
3. Ten liveness gaps strand runs, tasks, and parked chats across restarts and deploys. `select_outstanding_run_expiry.sql` reads `MAX(run_expires_at)` instead of `MIN`, reconnect supersede and draining replicas drop lapse timers, and `record_silence` never wakes parked chats. Expired tasks poison `select_waiting_work.sql`, `HeadRefresh::Unavailable` drops tasks without backoff, `Pause`/`Cancel` lags up to 10 seconds, single Pull Request (PR) check webhooks thrash `used_runs`, expired runs leave `billed_at IS NULL`, and `MintCredentialRequest` omits `fencing_token`.
4. `Up::Heartbeat` (`FOR NO KEY UPDATE`) collides with `Up::RenewBatch` (`FOR SHARE`) and `extend.rs` (`FOR UPDATE`) on `runner.runners`. Durable tasks with `reported: None` evict sibling chat `RunCache` entries, hot tables use `fillfactor = 100`, and `WakeQueue` (64) and Neural Autonomic Transport System (NATS) broadcast buffers (256) drop wakes under bursts.

**Solution summary:** First, fix hot row locks, `fillfactor`, `RunCache` isolation, buffer defaults, and Tom's Obvious Minimal Language (TOML) pool guidance up to `max_connections = 100` (§1). Next, add `thread.timers`, multi-replica `TimerDispatcher`, atomic early-cancel on turn intake, and zero-token timer sleep (§2). Then migrate `fleet.schedules` onto native `thread.timers` with deterministic jitter, caps, and full QStash removal (§3). Finally, close all ten liveness defects plus PR check aggregation (§4), and prove the stack end to end (§5).

**Design flow:** Turn intake writes to `thread.turns` and cancels matching `thread.timers` rows in one PostgreSQL transaction, then emits a best-effort NATS `af.timers.wake` hint. Each `agentsfleetd` replica runs `TimerDispatcher`, sleeping until `MIN(fire_at)` (capped at 30 seconds) or an `af.timers.wake` hint. On wakeup it claims up to 64 due rows with `FOR UPDATE SKIP LOCKED`, commits timer state before external HTTP I/O or post-commit `Subject::ThreadWake`, and dispatches domain handlers wired in `daemon/main`.

## PR Intent & comprehension handshake

- **PR title (eventual):** feat(daemon): add PostgreSQL timers, native crons, and daemon liveness fixes
- **Intent (one sentence):** Fleets sleep and wake durably on PostgreSQL timers and jittered native crons without QStash, while multi-replica failover and runner renewals avoid stranding or lock collisions.
- **Authoring handshake:** Indy approved replacing QStash with native PostgreSQL timers and crons, combining lock/fillfactor stabilization and liveness fixes into `M266_001`, and scaling `max_connections` up to 100 alongside lock fixes. ASSUMPTIONS I'M MAKING: 1. Clean-slate pre-launch rules (`NLG`, `.orly/LOCAL.md`) apply, removing QStash routes, sync columns, and client code in place. 2. Public schedule routes (`/v1/workspaces/{workspace_id}/fleets/{fleet_id}/schedules`) remain intact while dropping `POST .../schedules/{id}/sync`, `/v1/ingress/qstash/schedules`, and QStash-only view fields (`sync`, `last_error`, `ActivationPending`). 3. Scaling `[database.api] max_connections` to 100 in deploy TOML complements the lock and cache fixes without hardcoding 100 in Rust defaults.
- **Implementer handshake:** recorded in the Pull Request Session Notes at PLAN, before any edit (`SPEC-HANDSHAKE`).

## Implementing agent — read these first

1. `rustd/crates/daemon/afd_turns/src/admit.rs`: transaction boundary where turn intake cancels matching `thread.timers` rows.
2. `rustd/crates/daemon/afd_cron/src/service.rs`: current schedule lifecycle, `FleetCapReached`, and QStash sync surface being replaced.
3. `rustd/crates/daemon/afd_gateway/src/connection/departure/mod.rs`: runner departure, supersede, and drain paths where lapse timers drop.
4. `rustd/crates/daemon/afd_fleet/src/run/sql/run/select_waiting_work.sql`: scheduler wake probe poisoned by expired durable tasks.
5. `rustd/crates/daemon/afd_runner/src/capacity/mod.rs`: host-capacity lock helpers (`FOR UPDATE` vs `FOR KEY SHARE`).

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/pending/M266_001_P0_API_CLI_DOCS_INFRA_OBS_UI_POSTGRES_TIMERS_CRONS_AND_LIVENESS.md` | EDIT, then close into Notion (`workflow.memory`) | this spec |
| `rustd/crates/daemon/afd_db/src/migration.rs` | EDIT | register `20261207120000_thread_timers.sql` in ascending FK order (`MIG`) |
| `rustd/crates/daemon/afd_db/schema/20261108123650_thread_threads.sql` | EDIT | set `fillfactor = 70` on `thread.threads` |
| `rustd/crates/daemon/afd_db/schema/20261108125100_thread_turns.sql` | EDIT | set `fillfactor = 70` on `thread.turns` |
| `rustd/crates/daemon/afd_db/schema/20261108125000_fleet_durable_tasks.sql` | EDIT | set `fillfactor = 70` on `fleet.durable_tasks` |
| `rustd/crates/daemon/afd_db/schema/20261108123100_runner_runners.sql` | EDIT | set `fillfactor = 70` on `runner.runners` |
| `rustd/crates/daemon/afd_db/schema/20261108124400_billing_wallets.sql` | EDIT | set `fillfactor = 70` on `billing.wallets` |
| `rustd/crates/daemon/afd_db/schema/20261108124610_billing_usage_daily.sql` | EDIT | set `fillfactor = 70` on `billing.usage_daily` |
| `rustd/crates/daemon/afd_db/schema/20261108123000_fleet_activity_counters.sql` | EDIT | set `fillfactor = 70` on `fleet.activity_counters` |
| `rustd/crates/daemon/afd_db/schema/20261108122800_fleet_schedules.sql` | EDIT | remove QStash sync columns; add `exact_timing`, `max_iterations`, `daemon` |
| `rustd/crates/daemon/afd_db/schema/20261207120000_thread_timers.sql` | CREATE | `thread.timers` table (`schedule_id` FK), partial due index, early-cancel index, grants |
| `rustd/crates/foundation/af_core/src/error_code/request.rs` | EDIT | remove dead QStash codes (`SCHEDULE_SYNCING`, `SCHEDULE_STILL_REGISTERED`, `SCHEDULE_KEY_TAKEN`); verify `UZ-SCHED-009` / `UZ-RUN-004` |
| `rustd/crates/foundation/af_core/src/error_code/problem/` | EDIT | match error-code registry cleanup (`CODE-ERRREG`) |
| `rustd/crates/foundation/af_observability/src/metrics/census.tsv` | EDIT | declare timer fire counter and lag histogram with bounded labels |
| `rustd/crates/foundation/af_observability/src/metrics/declared/` | EDIT | register new timer metrics matching `census.tsv` |
| `rustd/crates/protocol/af_wire/src/credentials.rs` | EDIT | add required `fencing_token: u64` to `MintCredentialRequest` |
| `rustd/crates/protocol/af_wire/src/paths.rs` | EDIT | add runner timer verb paths; remove obsolete QStash/sync paths |
| `rustd/crates/protocol/af_wire/src/schedule_verb/mod.rs` | EDIT | align runner timer create/list/cancel payloads (`u64` fence, `daemon`) |
| `rustd/crates/protocol/af_wire/src/report.rs` | EDIT | add `sleeping` settle outcome for zero-token timer sleep |
| `rustd/crates/daemon/afd_bus/src/subject.rs` | EDIT | add `Subject::TimersWake` (`af.timers.wake`) |
| `rustd/crates/daemon/afd_bus/src/nats/mod.rs` | EDIT | wire `af.timers.wake` publish and subscribe |
| `rustd/crates/daemon/afd_bus/src/nats/tuning.rs` | EDIT | raise default NATS broadcast capacity from 256 to 4,096 |
| `rustd/crates/daemon/afd_bus/src/wake/config.rs` | EDIT | raise default `WakeQueue` capacity from 64 to 1,024 |
| `rustd/crates/daemon/afd_runner/src/capacity/mod.rs` | EDIT | expose `FOR KEY SHARE` (`share_host.sql`) helper for renewals while keeping `FOR UPDATE` for new assignments |
| `rustd/crates/daemon/afd_runner/src/silence.rs` | EDIT | return affected runner and parked-fleet outcome to caller without depending on `afd_bus` |
| `rustd/crates/daemon/afd_turns/src/incoming.rs` | EDIT | add optional `sender_id: Option<Uuid7>` for `sender` early-cancel matching |
| `rustd/crates/daemon/afd_turns/src/sql/admit_one.sql` | EDIT | atomically cancel matching `thread.timers` rows via Common Table Expression (CTE) |
| `rustd/crates/daemon/afd_turns/src/admit.rs` | EDIT | bind `sender_id` and emit `timer_early_cancelled` log on cancelled count > 0 |
| `rustd/crates/daemon/afd_turns/src/stage/` | EDIT | cancel matching timers on staged durable-task turns |
| `rustd/crates/daemon/afd_fleet/src/run/sql/renew_batch.sql` | EDIT | downgrade `runner.runners` lock from `FOR SHARE` to `FOR KEY SHARE` |
| `rustd/crates/daemon/afd_fleet/src/run/store.rs` | EDIT | route `Work::Existing` renewal lock to `FOR KEY SHARE` |
| `rustd/crates/daemon/afd_fleet/src/run/renew/extend.rs` | EDIT | acquire `FOR KEY SHARE` instead of `FOR UPDATE` on `runner.runners` |
| `rustd/crates/daemon/afd_fleet/src/run/renew/batch/rows.rs` | EDIT | keep sibling chat `RunCache` entries intact when durable tasks have `reported: None` |
| `rustd/crates/daemon/afd_fleet/src/run/renew/batch/frame.rs` | EDIT | partition cache-missed durable tasks to `Answer::PerRun` without returning `RUN_NOT_FOUND` |
| `rustd/crates/daemon/afd_fleet/src/run/sql/run/select_waiting_work.sql` | EDIT | exclude expired or run-exhausted durable tasks from wake probes |
| `rustd/crates/daemon/afd_fleet/src/run/sql/run/assign_turn_head.sql` | EDIT | meter and stamp `billed_at` when reaping expired predecessor runs |
| `rustd/crates/daemon/afd_fleet/src/run/deliver/mod.rs` | EDIT | schedule exponential `head_refresh_retry` timer on `HeadRefresh::Unavailable` |
| `rustd/crates/daemon/afd_fleet/src/run/mint/mod.rs` | EDIT | enforce `fencing_token` match before minting upstream credentials |
| `rustd/crates/daemon/afd_fleet/src/run/scope.rs` | EDIT | return stale-fence conflict (`UZ-RUN-004`, 409) distinct from missing run (404) |
| `rustd/crates/daemon/afd_fleet/src/run/sql/run/select_run_scope_for_mint.sql` | EDIT | fetch active `fencing_token` for credential-mint validation |
| `rustd/crates/daemon/afd_fleet/src/durable_task/control.rs` | EDIT | stamp `thread.runs.cancel_requested_at` and publish `Command::Cancel` on pause/cancel |
| `rustd/crates/daemon/afd_fleet/src/durable_task/waits/wake.rs` | EDIT | aggregate PR checks in `wait_checks` JSONB and wire out-of-tx `wait_recheck` handler |
| `rustd/crates/daemon/afd_approval/src/` | EDIT | expose expired approval-gate sweep handler for `TimerDispatcher` |
| `rustd/crates/daemon/afd_fleet_lifecycle/src/` | EDIT | replace QStash `release_fleet_on` with transactional `fleet.schedules` + `thread.timers` cascade |
| `rustd/crates/daemon/afd_cron/Cargo.toml` | EDIT | drop QStash HTTP/JSON Web Token (JWT) dependencies |
| `rustd/crates/daemon/afd_cron/src/` | EDIT / DELETE | delete `qstash/` and `verifier.rs`; add `TimerDispatcher`, `TimerHandler` trait, Blake3 jitter, and caps |
| `rustd/crates/daemon/afd_gateway/src/scheduler/lapse/select_outstanding_run_expiry.sql` | EDIT | query `MIN(run_expires_at)` instead of `MAX(run_expires_at)` |
| `rustd/crates/daemon/afd_gateway/src/connection/departure/mod.rs` | EDIT | keep lapse/silence wake active on supersede and drain; publish `ThreadWake` after `record_silence` |
| `rustd/crates/daemon/afd_gateway/src/connection/dispatch/renewal.rs` | EDIT | align `RunCache` miss partitioning with `frame.rs` |
| `rustd/crates/daemon/afd_gateway/src/connection/cache/mod.rs` | EDIT | preserve chat run cache entries across mixed durable-task batches |
| `rustd/crates/daemon/afd_http/src/route/webhook.rs` | EDIT | remove `/v1/ingress/qstash/schedules` route |
| `rustd/crates/daemon/afd_http/src/route/fleet.rs` | EDIT | remove `POST .../schedules/{id}/sync` route |
| `rustd/crates/daemon/afd_http/src/route/runner.rs` | EDIT | mount `POST/GET/DELETE /v1/runners/me/runs/{run_id}/timers` |
| `rustd/crates/daemon/afd_api/src/router/mount.rs` | EDIT | drop QStash ingress mount and wire runner timer mount |
| `rustd/crates/daemon/afd_api/tests/route_inventory.rs` | EDIT | update route inventory for retired QStash/sync and new timer routes |
| `rustd/crates/daemon/afd_api/tests/route_meta_total.rs` | EDIT | update route total counts (`LOCAL.md`) |
| `rustd/crates/daemon/afd_api_wire/src/schedule/view.rs` | EDIT | remove QStash `sync`, `last_error`, `ActivationPending`; add `exact_timing`, `max_iterations`, `daemon` |
| `rustd/crates/daemon/afd_api_wire/src/schedule/patch.rs` | EDIT | expose `exact_timing`, `max_iterations`, `daemon` on create/patch |
| `rustd/crates/daemon/afd_api_wire/src/ingress.rs` | EDIT | remove QStash ingress wire types |
| `rustd/crates/daemon/afd_api_ingress/src/handler/webhook/qstash_route/mod.rs` | DELETE | retire QStash webhook ingress handler |
| `rustd/crates/daemon/afd_api_tenant/src/handler/schedule/` | EDIT | drop `:sync` handler; validate new native schedule fields via `garde` |
| `rustd/crates/daemon/afd_api_runner/src/handler/runner/` | EDIT | add fenced `timers` handlers; wire `MintCredentialRequest.fencing_token` |
| `rustd/crates/daemon/main/src/` | EDIT | wire `TimerDispatcher` + domain `TimerHandler` callbacks; drop `[connectors.qstash]` config and preflight |
| `rustd/crates/runner/afr_tools/src/verbs/` | EDIT | update runner `schedule` verb to call `/timers` with snake_case schema |
| `rustd/crates/runner/afr_supervisor/src/credentials/mod.rs` | EDIT | attach active `fencing_token` to `MintCredentialRequest` |
| `rustd/guffbolt/src/drive/mod.rs` | EDIT | support `Ending::Sleeping` for zero-token timer yield |
| `rustd/guffbolt/src/step/mod.rs` | EDIT | record sleeping step settlement cleanly |
| `rustd/guffbolt/src/tool/output.rs` | EDIT | add `ToolOutput::yield_turn` variant |
| `rustd/guffbolt/src/tools/schedule/` | EDIT | replace legacy `schedule`/`cron_*` tools with unified timer/cron schema |
| `rustd/crates/e2e/af_e2e/tests/` | EDIT | add `integration_` end-to-end tests for timers, crons, early-cancel, and failover |
| `cli/src/lib/api-paths.ts` | EDIT | remove `wsFleetScheduleSyncPath` |
| `cli/src/commands/schedule/` | EDIT | drop obsolete `:sync` subcommand and render native schedule fields |
| `ui/packages/app/lib/api/workspace-proxy/path.ts` | EDIT | remove obsolete schedule `:sync` proxy path |
| `ui/packages/app/lib/api/schedules.ts` | EDIT | drop `sync`/`last_error`/`ActivationPending` from schedule schema and UI consumers |
| `docker-compose.yml` | EDIT | remove `qstash` emulator container and service wiring |
| `make/test-infra.mk` | EDIT | remove QStash container startup, healthcheck, and env exports from test-infra lane |
| `scripts/test-infra-ports.sh` | EDIT | remove QStash port binding from local test infrastructure |
| `scripts/local-dev.sh` | EDIT | remove QStash emulator lifecycle from local dev startup |
| `scripts/local-dev-state.sh` | EDIT | remove QStash state probes |
| `scripts/local-dev-test.sh` | EDIT | update local dev tests for zero QStash containers |
| `scripts/local-dev-live-test.sh` | EDIT | update live local dev tests for native PostgreSQL timer firing |
| `deploy/local/bootstrap.ts` | EDIT | remove local `qstash` credential bag bootstrap |
| `deploy/local/bootstrap-secrets.test.ts` | EDIT | remove QStash secret bag assertions |
| `cli/test/acceptance/schedule-live.spec.ts` | EDIT | drive live schedule acceptance through native `TimerDispatcher` with zero QStash container |
| `cli/test/schedule-verbs.unit.test.ts` | EDIT | align schedule verb unit tests with native schedules |
| `rustd/crates/daemon/afd_cron/src/testing/` | CREATE | `test-util` fake clock, fake scheduler, and fake monitor harness for deterministic timer/liveness testing |
| `deploy/fly/agentsfleetd-prod/agentsfleetd.toml` | EDIT | raise `max_connections = 100` and `wake_queue_capacity_fleets = 1024`; drop `[connectors.qstash]` |
| `.github/workflows/deploy-dev-verify.yml` | EDIT | drop `platform_secret_sync.sh qstash` step |
| `.github/workflows/release.yml` | EDIT | drop `platform_secret_sync.sh qstash` step |
| `public/openapi.json` | EDIT | regenerate via `agentsfleetd --no-banner openapi` |
| `docs/architecture/config_reference.md` | EDIT | remove `[connectors.qstash]`; document `[timers]`, `[schedules]`, and `max_connections` |
| `docs/architecture/run_flow.md` | EDIT | document `thread.timers`, `Ending::Sleeping`, and fenced credential mint |
| `docs/architecture/scaling.md` | EDIT | document `fillfactor = 70`, `FOR KEY SHARE`, and `max_connections` scaling to 100 |
| `docs/architecture/data_flow.md` | EDIT | replace QStash schedule fire flow with `TimerDispatcher` |
| `docs/architecture/thread_model.md` | EDIT | document `thread.timers` ownership and early-cancel |
| `docs/architecture/datastore_scaling.md` | EDIT | document `af.timers.wake` and adaptive `MIN(fire_at)` dispatcher read |

Post-merge follow-up outside this repository (`.orly/LOCAL.md`): open a matching branch in `~/Projects/docs` to publish changelog notes and sync OpenAPI navigation.

## Applicable Rules

- **`code.md`** — `FLL` (file ≤350 lines, function ≤50, method ≤70), `NLG` (remove QStash and old schedule verbs in place), `ORP`, `GRD`, `CODE-MSID`, `CODE-ERRREG`.
- **`languages/rust.md`** — `ERR-RS`, `RS-UNWRAP`, `RS-FROM`, `RS-MAPERR`, `RS-COMBOS`, `RS-RACE`.
- **`domains/sql.md`** — `MIG`, `SQL-ORDER`, `SGR`, `STS`, `SQL-TIMECOL`, `SQL-STATUS`, `SQL-COUNTER`, `SQL-ID`, `SQL-SWEEPCLOCK`, `SQL-LOCKCLOCK`, `SQL-ONEFACT`, `CNX`, `TXN`, `SQL-PREPARE`, `SQL-ROLE`, `SQL-RETRYKEY`.
- **`domains/http.md` & `domains/http-responses.md`** — `HTTP-ROUTE`, `HTTP-GARDE`, `HTTP-FIELD` (no `is_` boolean prefix), `HTTP-DURATION`, `HTTP-STATUS`, `HTTP-STATEEXT`, `HTTP-REGISTRY`, `HTTP-PROBLEM` (Request for Comments (RFC) 7807).
- **`domains/auth.md`** — runner credential-mint fencing verification before provider mint.
- **`domains/logging.md`** — `LOG-EVENT`, `LOG-FIELDS`, `LOG-HOIST`, `LOG-CODE`, `LOG-SECRET`, `LOG-PAIR`, `OBS`.
- **`tests.md`** — `TCF`, `TST-NAM`, `TEST-LANE` (`integration_*` naming in `rustd/.config/nextest.toml`), `TEST-CONTEND`, `TEST-INJECT`, `TEST-NEG`, `TEST-RACE`, `TEST-SKIP`.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `make lint-all` (`ast-grep`, `rustfmt`, `clippy -D warnings`, `cargo shear`, Command-Line Interface (CLI)/app lint) | yes — Rust, SQL, CLI, User Interface (UI), workflows, and docs change | drop QStash crates and workflow hooks cleanly; regenerate `public/openapi.json` |
| `make test-unit` & `make test-integration` | yes — daemon, runner, `guffbolt`, CLI, and Web App suites change | keep datastore tests named `integration_*`; keep CLI and app at 100% coverage |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes — `afd_cron`, `afd_turns`, `afd_gateway`, `afd_fleet` | split `TimerDispatcher` into `claim.rs`, `jitter.rs`, `handler.rs`, `dispatcher.rs` |

## Prior-Art / Reference Implementations

- **Reference:** `rustd/crates/daemon/afd_outbound/src/` (`FOR UPDATE SKIP LOCKED` claim worker with NATS wake hints) and `rustd/crates/daemon/afd_turns/src/admit.rs` (atomic intake + post-commit NATS wake). Divergence: `TimerDispatcher` sleeps until `MIN(fire_at)` (capped at 30 seconds) and dispatches domain work through an inverted `TimerHandler` trait wired in `daemon/main`.
- **CLI six-practice compliance (`SPEC-PRIOR`):** `cli/src/commands/schedule/` keeps command/handler/error files separate, handlers never print or exit, one rendering layer formats output, errors return structured JSON with suggestion and retry fields, handler/in-process/subprocess test tiers stay at 100% coverage, and non-terminal stdout defaults to JSON.

## Sections (implementation slices)

### §1 — Stabilize hot locks, table fillfactor, cache isolation, and wake buffers

Remove database lock collisions and burst drops before adding timer traffic. Downgrade `renew_batch.sql` (`FOR SHARE` to `FOR KEY SHARE`) and `extend.rs` via `afd_runner::capacity` (`FOR UPDATE` to `FOR KEY SHARE`, keeping `FOR UPDATE` only for new assignments) so renewals never block `Up::Heartbeat`. Keep `[runners] fallback_renewals_in_flight` configurable (default 8).

Partition `RunCache` misses in `rows.rs`, `frame.rs`, and `renewal.rs` so durable tasks with `reported: None` route to `Answer::PerRun` without evicting sibling chat runs or returning `RUN_NOT_FOUND`. Set `fillfactor = 70` on `thread.threads`, `thread.turns`, `fleet.durable_tasks`, `runner.runners`, `billing.wallets`, `billing.usage_daily`, and `fleet.activity_counters`. Raise defaults for NATS broadcast capacity (256 to 4,096) and `WakeQueue` capacity (64 to 1,024), updating `deploy/fly/agentsfleetd-prod/agentsfleetd.toml` (`max_connections = 100`, `wake_queue_capacity_fleets = 1024`) while keeping `[database.api] max_connections` TOML-configurable.

- **Dimension 1.1** (`DONE`) — concurrent `Up::Heartbeat` and `Up::RenewBatch` / `extend` acquire compatible `runner.runners` locks without waiting → Test `integration_heartbeat_and_renew_do_not_block_each_other` (integration, `afd_fleet`): hold heartbeat tx open on `runner.runners` and run both `renew_batch` and durable-task `extend` concurrently → both commit without hitting `lock_timeout`. False pass rejected: running locks sequentially.
- **Dimension 1.2** (`DONE`) — mixed host batch preserves sibling chat `RunCache` entries and routes durable tasks without `RUN_NOT_FOUND` → Test `test_durable_task_does_not_evict_sibling_chat_run_cache` (unit, `afd_fleet`): pass one durable task (`reported: None`) and three cached chat runs into `triage`/`kept_rows` → all three chat runs stay cached and the durable task resolves as `Answer::PerRun`, never `RUN_NOT_FOUND`. False pass rejected: marking the durable task `RUN_NOT_FOUND`.
- **Dimension 1.3** (`DONE`) — `WakeQueue` absorbs a 1,000-fleet burst without evictions → Test `test_wake_queue_retains_thousand_fleet_burst` (unit, `afd_bus`): enqueue 1,000 distinct fleet wakes → zero evictions and zero lost `fold_fleets`. False pass rejected: testing fewer than 65 fleets.

### §2 — Durable PostgreSQL timers (`thread.timers`), early-cancel, and zero-token sleep

Create `20261207120000_thread_timers.sql` (registered in `migration.rs`) with Universally Unique Identifier version 7 (`UUIDv7`) `id`, nullable `workspace_id`, `fleet_id`, `thread_id`, `schedule_id` (`REFERENCES fleet.schedules(id) ON DELETE CASCADE`), `timer_type`, `prompt`, `fire_at`, `cancel_condition`, `cancel_sender_id` (`UUID`), `cron_expression`, `timezone`, `exact_timing`, `max_iterations`, `fired_count`, `daemon`, `created_by_run_id`, `cancelled_at`, `fired_at`, `created_at`, and `updated_at`. Follow `STS` strictly: zero SQL `CHECK (col IN (...))` or `DEFAULT 'value'` literals; validate enums via Rust types and `garde`. Index active rows with `idx_timers_due ON thread.timers (fire_at) WHERE cancelled_at IS NULL AND fired_at IS NULL` and deduplicate cluster system timers via a unique partial index on `(timer_type) WHERE workspace_id IS NULL AND cancelled_at IS NULL AND fired_at IS NULL`.

Build `TimerDispatcher` inside `afd_cron` with adaptive `MIN(fire_at)` sleep capped at 30 seconds (`fire_at <= statement_timestamp()` per `SQL-SWEEPCLOCK`), debounced (100ms) NATS `af.timers.wake` wakeups, and `FOR UPDATE SKIP LOCKED` claims of up to 64 rows per batch. Dispatch domain work through an inverted `TimerHandler` trait wired in `daemon/main` (`afd_fleet`, `afd_approval`, `afd_gateway`). In `afd_turns` (`admit_one.sql` CTE and `Turns::stage`), cancel matching `cancel_condition = 'any'` or `cancel_condition = 'sender' AND cancel_sender_id = $sender_id` rows in the same transaction as turn intake. Replace `guffbolt`'s `schedule`/`cron_*` tools with one unified `schedule` verb wired to `POST/GET/DELETE /v1/runners/me/runs/{run_id}/timers` and `ToolOutput::yield_turn` / `Ending::Sleeping` so sleeping turns settle and release runner slots immediately.

- **Dimension 2.1** (`DONE`) — barrier-synchronized multi-replica dispatchers fire a one-shot timer once and record metrics → Test `integration_one_shot_timer_fires_once_under_contention` (integration, `afd_cron`): release 100 concurrent dispatcher claim tasks from a barrier against one due timer (`TEST-CONTEND`) → exactly one turn written, `fired_at` stamped once, and `agentsfleet_timers_fired_total{outcome="fired"}` + `agentsfleet_timers_fire_lag_seconds` increment once. False pass rejected: fewer than 100 barrier callers or omitting metric checks.
- **Dimension 2.2** (`DONE`) — message intake atomically cancels matching timers and logs `timer_early_cancelled` → Test `integration_admit_cancels_matching_timer_atomically` (integration, `afd_turns`): arm `never`, `any`, and `sender = $uuid` timers and admit a message with `sender_id = $uuid` → `any` and `sender` rows get `cancelled_at`, `never` stays live, and structured `timer_early_cancelled` log records `cancelled_count = 2` with zero message body. False pass rejected: cancelling in a separate transaction.
- **Dimension 2.3** (`DONE`) — NATS wake outage still fires due timers within the 30-second PostgreSQL poll cap → Test `integration_timer_dispatcher_recovers_when_nats_wake_is_dropped` (integration, `afd_cron`): drop `af.timers.wake` hints and advance clock → dispatcher fires due timer on its bounded poll without losing the row. False pass rejected: depending solely on NATS delivery.
- **Dimension 2.4** (`DONE`) — malformed timer inputs, stale `fencing_token`, or archived-fleet fire are refused safely → Test `integration_timer_verb_rejects_invalid_input_stale_fence_and_archived_fleet` (integration, `afd_api_runner`): submit zero duration, missing `cancel_sender_id`, stale `u64` fence (`UZ-RUN-005`, `af_core::error_code::RUN_STALE_FENCING_TOKEN`), and fire on an archived fleet → 400 or 409 `UZ-*` RFC 7807 errors with zero rows written, and archived-fleet fire marks timer `cancelled_at` with `outcome="cancelled_race"`. False pass rejected: accepting zero duration or panicking on archived fleet.
- **Dimension 2.5** (`DONE`) — sleeping turn releases runner slot and resumes on fire → Test `integration_sleeping_turn_releases_runner_slot_until_fire` (e2e, `af_e2e`): run agent calling `schedule(duration_seconds: 2)` → run settles as `sleeping`, runner slot becomes idle, and timer fire launches the follow-up turn. False pass rejected: holding the slot across the wait.

### §3 — Native recurring crons with jitter, caps, and full QStash retirement

Move `fleet.schedules` onto native `thread.timers` (`timer_type = 'cron'`, `schedule_id` FK) inside the same PostgreSQL transaction as create, edit, pause, or delete. Store active clock state (`fire_at`, `fired_count`) solely in `thread.timers` (`SQL-ONEFACT`). Compute deterministic jitter when `exact_timing = false` as `u64::from_le_bytes(blake3(timer_id || fired_count)[..8]) % min((next_boundary - prev_boundary) / 4, 60s)`. Skip missed ticks after downtime by advancing from `statement_timestamp()` to the next future boundary (zero catch-up storm).

Stamp `fired_at` when `fired_count >= max_iterations` (emitting `outcome = "exhausted"`), and cancel non-daemon (`daemon = false`) timers when their owning task ends. Enforce TOML-configured `[schedules]` caps bounded by the 100-row list page (`max_fleet_authored_per_fleet = 16` → HTTP 409 `UZ-SCHED-009` `SCHEDULE_CAP_REACHED`; `max_total_per_fleet = 64` → HTTP 409 `UZ-SCHED-003` `SCHEDULE_LIMIT_REACHED`). Delete `afd_cron/src/qstash/`, `verifier.rs`, `/v1/ingress/qstash/schedules`, `POST .../schedules/{id}/sync`, QStash view fields, `[connectors.qstash]`, `docker-compose.yml` `qstash` container, `make/test-infra.mk` + `scripts/local-dev*.sh` QStash container hooks, bootstrap bags, and workflow secret-sync steps in place. Ship a deterministic `test-util` fake clock, fake scheduler, and fake liveness monitor harness under `afd_cron/src/testing/` so unit, integration, and acceptance tests exercise timer dispatch, cron fires, downtime skips, and liveness sweeps in milliseconds without external containers.

- **Dimension 3.1** (`DONE`) — Blake3 jitter spreads crons deterministically while `exact_timing = true` fires at `:00` and downtime skips missed ticks → Test `test_cron_jitter_is_deterministic_exact_opts_out_and_skips_downtime` (unit, `afd_cron`): evaluate 100 `*/5 * * * *` IDs across two runs plus a 3-hour downtime gap → identical `[0s, 60s)` spread, `0s` for `exact_timing = true`, and single next-future fire after downtime. False pass rejected: using `DefaultHasher` or catching up 36 missed ticks.
- **Dimension 3.2** (`DONE`) — `max_iterations` halts recurring fires and `daemon = false` cancels on task end → Test `integration_bounded_and_task_scoped_crons_stop_cleanly` (integration, `afd_cron`): fire a `max_iterations = 2` cron three intervals → 2 turns admitted and `outcome="exhausted"` recorded; end task owning `daemon = false` and `daemon = true` crons → only task-scoped cron cancels. False pass rejected: firing a third turn.
- **Dimension 3.3** (`DONE`) — schedule caps return `UZ-SCHED-009` / `UZ-SCHED-003` (HTTP 409) and fleet delete cascades cleanly → Test `integration_schedule_caps_and_fleet_delete_cascade` (integration, `afd_api_tenant`): exceed fleet-authored cap → 409 `UZ-SCHED-009`; exceed total cap → 409 `UZ-SCHED-003`; delete fleet → cascades all `fleet.schedules` and `thread.timers` rows with zero external HTTP calls. False pass rejected: leaving `FleetCapReached` unreachable.
- **Dimension 3.4** (`DONE`) — invalid cron, invalid Internet Assigned Numbers Authority (IANA) timezone, or retired QStash/sync routes fail cleanly → Test `integration_invalid_cron_and_retired_qstash_routes_rejected` (integration, `afd_api_ingress`): POST bad cron or timezone → 400; POST `/v1/ingress/qstash/schedules` or `/sync` → 404. False pass rejected: leaving QStash or `/sync` mounted.

### §4 — Close all ten daemon liveness defects and aggregate PR check waits

Close all ten failover and stranding defects through PostgreSQL and `TimerDispatcher`:
1. Change `select_outstanding_run_expiry.sql` from `MAX(run_expires_at)` to `MIN(run_expires_at)`.
2. Keep `lease_reaper` active across immediate runner reconnect supersede in `departure/mod.rs`.
3. Keep `lease_reaper` active when a draining replica hands off live runs.
4. Return offline runner and parked-fleet outcomes from `afd_runner/src/silence.rs` so `afd_gateway` publishes `Subject::ThreadWake` and calls `wake.recheck()` immediately.
5. Filter expired or run-exhausted tasks out of `select_waiting_work.sql` and run periodic `TimerDispatcher` sweeps for expired durable tasks and expired `fleet.approval_gates`.
6. On `HeadRefresh::Unavailable` in `afd_fleet/src/run/deliver/mod.rs`, schedule `head_refresh_retry` via `thread.timers` with bounded exponential backoff (2s initial, 2x factor, 60s max, 5 retries before `blocked`).
7. In `durable_task/control.rs`, stamp active `thread.runs.cancel_requested_at` in the control transaction and emit `Command::Cancel` post-commit.
8. In `assign_turn_head.sql`, meter lapsed predecessor runtime up to `LEAST(statement_timestamp(), run_expires_at)` and stamp `billed_at` so revoked runners delete cleanly.
9. Require `fencing_token: u64` on `MintCredentialRequest` and reject stale tokens with HTTP 409 `UZ-RUN-004` (`current_state: "superseded"`) in `afd_fleet/src/run/mint/mod.rs` + `scope.rs`.
10. Aggregate PR checks in `fleet.durable_tasks.wait_checks` JSONB: wake immediately on any failing conclusion or once all required checks on `wait_expected_head` succeed. Back waits with `wait_recheck` (30s): claim and advance `fire_at` in a short tx and commit first, call GitHub HTTP with zero database connection held (`CNX`), then open a second short tx to wake or clear.

- **Dimension 4.1** — `MIN(run_expires_at)`, reconnect supersede, replica drain, and `record_silence` wake never strand runs or parked chats → Test `integration_liveness_min_expiry_supersede_drain_and_silence_wake` (integration, `afd_gateway`): seed +3s and +38s runs, supersede runner with `running = []`, drain replica, and silence a parked-chat runner → dead run reaps at +3s with `billed_at` stamped and parked chat wakes immediately without waiting 10 minutes. False pass rejected: waiting 38s or 10m.
- **Dimension 4.2** — expired tasks and approval gates sweep cleanly and revoked runners delete with 204 → Test `integration_expired_tasks_approval_gates_and_runner_delete` (integration, `afd_fleet`): expire a durable task, an approval gate, and a runner lease → `select_waiting_work` returns `false`, sweep transitions both expired records cleanly, and deleting the revoked runner returns 204. False pass rejected: skipping approval-gate expiry or runner `DELETE`.
- **Dimension 4.3** — `HeadRefresh::Unavailable` retries with bounded backoff and `Pause`/`Cancel` sends immediate `Command::Cancel` → Test `integration_head_refresh_backoff_and_immediate_task_cancel` (integration, `afd_fleet`): inject `HeadRefresh::Unavailable` → retries schedule at 2s, 4s, ..., stopping at 5 retries (`blocked`); call `Pause`/`Cancel` on running task → `cancel_requested_at` updates and `Command::Cancel` publishes immediately. False pass rejected: dropping ready tasks silently or waiting 10s for cancel.
- **Dimension 4.4** — stale `fencing_token` on `MintCredentialRequest` returns HTTP 409 `UZ-RUN-004` → Test `integration_mint_credential_rejects_stale_fencing_token` (integration, `afd_api_runner`): issue fence 2, submit fence 1 → 409 `UZ-RUN-004` (`current_state: "superseded"`) with zero provider call. False pass rejected: returning 404 or ignoring fence.
- **Dimension 4.5** — PR check aggregation avoids `used_runs` thrashing and out-of-tx `wait_recheck` recovers dropped webhooks → Test `integration_pr_wait_aggregates_checks_and_recovers_out_of_tx` (integration, `afd_fleet`): deliver 1 of 3 passing checks → task stays `Waiting` (`used_runs` unchanged); drop final webhook and run `wait_recheck` while verifying zero pool connection held during GitHub HTTP → task wakes once. False pass rejected: holding a database connection across GitHub HTTP.

### §5 — End-to-end verification and OpenAPI/documentation sync

Run an end-to-end test against live daemon, PostgreSQL, NATS, runner, and built `agentsfleet` CLI covering schedule creation, jittered firing, one-shot early-cancel, and runner failover. Regenerate `public/openapi.json` and update architecture docs (`config_reference`, `run_flow`, `scaling`, `data_flow`, `thread_model`, `datastore_scaling`).

- **Dimension 5.1** — end-to-end schedule management, native firing, and early-cancel pass through live daemon and built CLI → Test `integration_e2e_native_schedules_and_early_cancel_timers` (e2e, `af_e2e`): create schedule via built `agentsfleet` CLI, run agent one-shot timer and early-cancel race → native fire succeeds, cancelled timer never fires, and zero QStash calls exist. False pass rejected: stubbing `TimerDispatcher` or bypassing the CLI binary.

## Interfaces

- **PostgreSQL `thread.timers`:** primary key `id` (`UUIDv7`), nullable `workspace_id`/`fleet_id`/`thread_id`/`schedule_id` (`UUID`), `timer_type` (`one_shot` | `cron` | `wait_recheck` | `lease_reaper` | `expired_task_sweep` | `approval_sweep` | `head_refresh_retry`), `cancel_condition` (`never` | `any` | `sender`), `cancel_sender_id` (`UUID`), `exact_timing` (`BOOLEAN`), `max_iterations` (`INTEGER`), `fired_count` (`INTEGER`), `daemon` (`BOOLEAN`), `fire_at`, `cancelled_at`, `fired_at`, `created_at`, `updated_at`.
- **Runner timers (`POST/GET/DELETE /v1/runners/me/runs/{run_id}/timers`):** `POST` accepts `fencing_token: u64`, `item_id`, `call_number`, `prompt`, either `duration_seconds` (+ `timer_condition`, optional `cancel_sender_id: Uuid7`) or `cron_expression` (+ optional `timezone`, `exact_timing`, `max_iterations`, `daemon`), returning `201 Created { timer_id, fire_at }`.
- **Fenced credential mint (`POST /v1/runners/me/credentials/mint`):** requires `fencing_token: u64`; stale fence returns HTTP 409 `UZ-RUN-004` (`current_state: "superseded"`).
- **Tenant schedules (`POST/PATCH /v1/workspaces/{workspace_id}/fleets/{fleet_id}/schedules`):** adds optional `exact_timing`, `max_iterations`, `daemon`; drops `sync`, `last_error`, `ActivationPending`, `POST .../schedules/{id}/sync`, and `POST /v1/ingress/qstash/schedules`.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Duplicate timer fire across replicas | failure | 100 dispatcher claims wake simultaneously | `FOR UPDATE SKIP LOCKED` claims once and stamps `fired_at` atomically | `integration_one_shot_timer_fires_once_under_contention` |
| Race between intake and timer fire | failure | Matching message arrives at `fire_at` | Admission CTE and claim contend on timer row; winner commits, loser emits nothing | `integration_admit_cancels_matching_timer_atomically` |
| Dropped NATS wake hint | failure | NATS unreachable during timer insert | Dispatcher falls back to 30-second indexed `MIN(fire_at)` poll | `integration_timer_dispatcher_recovers_when_nats_wake_is_dropped` |
| Invalid timer input, stale fence, or archived fleet | security | Bad duration, missing sender UUID, stale fence, or deleted fleet | 400 or 409 `UZ-*` RFC 7807 error; archived fire stamps `cancelled_at` | `integration_timer_verb_rejects_invalid_input_stale_fence_and_archived_fleet` |
| Stale runner mints upstream credential | security | Superseded runner calls mint after failover | HTTP 409 `UZ-RUN-004` before contacting upstream provider | `integration_mint_credential_rejects_stale_fencing_token` |
| Runaway agent schedule creation | capacity | Fleet exceeds schedule cap | HTTP 409 `UZ-SCHED-009` (fleet-authored) or `UZ-SCHED-003` (total) | `integration_schedule_caps_and_fleet_delete_cascade` |
| Heartbeat vs renewal lock collision | capacity | Concurrent `Up::Heartbeat` and renewal on same runner | Compatible `FOR NO KEY UPDATE` vs `FOR KEY SHARE` locks; zero wait | `integration_heartbeat_and_renew_do_not_block_each_other` |
| Dropped GitHub webhook or slow GitHub API | failure | Missed check webhook or 10s GitHub latency | `wait_recheck` commits lease before HTTP I/O (`CNX`) and wakes once settled | `integration_pr_wait_aggregates_checks_and_recovers_out_of_tx` |
| Supersede, drain, or silence strands runs/chats | failure | Runner restarts, replica drains, or host goes silent | `MIN(run_expires_at)` reaper + `record_silence` `ThreadWake` recover immediately | `integration_liveness_min_expiry_supersede_drain_and_silence_wake` |
| `HeadRefresh::Unavailable` or lagged cancel | failure | Transient GitHub outage or user clicks Pause | Exponential timer backoff up to 5 tries; immediate `Command::Cancel` | `integration_head_refresh_backoff_and_immediate_task_cancel` |

## Invariants

1. **Single-fire timer authority:** `thread.timers.fired_at` and `cancelled_at` mutate only under row locks (`FOR UPDATE SKIP LOCKED` / admission CTE), preventing double fire or post-cancel fire (`afd_cron` + `afd_turns`; counterexample test: `integration_one_shot_timer_fires_once_under_contention`).
2. **Zero external scheduler dependency:** No active code, workflow, compose service, or OpenAPI route references QStash once §3 lands (verified by R5 root grep).
3. **Zero database pool held during external HTTP:** `wait_recheck` commits its claim lease before calling GitHub (`afd_fleet/src/durable_task/waits/wake.rs`; counterexample test: `integration_pr_wait_aggregates_checks_and_recovers_out_of_tx`).
4. **Compatible runner row locks and fenced minting:** Renewals never hold `FOR SHARE`/`FOR UPDATE` on `runner.runners`, and every credential mint checks `fencing_token: u64` (`afd_fleet` + `afd_api_runner`; counterexample test: `integration_mint_credential_rejects_stale_fencing_token`).

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `agentsfleet_timers_fired_total` | operator | `TimerDispatcher` resolves a claimed timer (`census.tsv` counter) | `timer_type`, `outcome` (`fired`, `cancelled_race`, `exhausted`) | bounded enum labels only; zero prompts or emails | `integration_one_shot_timer_fires_once_under_contention` + `integration_bounded_and_task_scoped_crons_stop_cleanly` |
| `agentsfleet_timers_fire_lag_seconds` | operator | Due timer is claimed past `fire_at` (`census.tsv` histogram, buckets `0.05..60s`) | `timer_type`, `exact_timing` | bucketed lag only | `integration_one_shot_timer_fires_once_under_contention` |
| `timer_early_cancelled` (log) | operator | `afd_turns` cancels armed timers | `thread_id`, `cancel_condition`, `cancelled_count` | zero message body or sender secrets | `integration_admit_cancels_matching_timer_atomically` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | Hot locks, `RunCache` isolation, and 1,000-fleet `WakeQueue` pass (§1) | `make test-unit && make test-integration` (covers D1.1–D1.3 via `cargo nextest` `--all-features`) | exit 0 | P0 | |
| R2 | Multi-replica timers, early-cancel, NATS fallback, refusals, and sleeping turn pass (§2) | `make test-integration` (covers `integration_one_shot_timer_fires_once_under_contention` through D2.5) | exit 0 | P0 | |
| R3 | Native crons jitter via Blake3, enforce caps, and reject retired routes (§3) | `make test-unit && make test-integration` (covers D3.1–D3.4) | exit 0 | P0 | |
| R4 | All ten liveness fixes and out-of-tx PR check wait pass (§4) | `make test-integration` (covers D4.1–D4.5) | exit 0 | P0 | |
| R5 | Zero active QStash symbols remain from repo root (§3) | `git grep -n -i -w qstash -- . ':(exclude)docs/v2/**' ':(exclude)docs/reviews/**' ':(exclude)playbooks/operations/acceptance/baselines/**'` | no output | P0 | |
| R6 | End-to-end native schedule and timer flow passes through built CLI (§5) | `make test-integration` (`integration_e2e_native_schedules_and_early_cancel_timers`) | exit 0 | P0 | |
| S1 | Declared lint gate green | `make lint-all` | exit 0 | P0 | |
| S2 | Declared unit suite green | `make test-unit` | exit 0 | P0 | |
| S3 | Declared integration suite green | `make test-integration` | exit 0 | P0 | |
| S4 | Version manifests aligned | `make check-version` | exit 0 | P0 | |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

## Dead Code Sweep

Root-wide `git grep -n -i -w qstash` baseline at `9b5221cd4` spans `docker-compose.yml`, `.github/workflows/{deploy-dev-verify,release}.yml`, `deploy/local/bootstrap*.ts`, `rustd/crates/daemon/afd_cron/src/qstash/`, `afd_api_ingress/.../qstash_route/`, `cli/test/`, and `docs/architecture/{config_reference,data_flow}.md`.

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| All QStash production, workflow, compose, and test references | `git grep -n -i -w qstash -- . ':(exclude)docs/v2/**' ':(exclude)docs/reviews/**' ':(exclude)playbooks/operations/acceptance/baselines/**'` | no output |
| `qstash_route` handler and `/v1/ingress/qstash` | `git grep -n "ingress/qstash" -- . ':(exclude)docs/v2/**' ':(exclude)docs/reviews/**'` | no output |
| `wsFleetScheduleSyncPath` and schedule `:sync` route | `git grep -n "wsFleetScheduleSyncPath" -- . ':(exclude)docs/v2/**'` | no output |

## Out of Scope

- Replacing `thread.threads` and `thread.turns` with `exec.lanes`, `exec.inbox`, and host-connection leases: covered in `M266_002`.
- Packed Content-Addressed Storage (CAS) and streaming checkpoint restore: covered in `M266_003`.
- Background shell `manage_task`, per-process sub-cgroups, and cross-turn async subagents: covered in `M266_004`.

---

## Product Clarity (authoring record)

1. **Successful user moment** — An operator or agent schedules a 90-second timer or recurring cron that sleeps at zero tokens, cancels on early reply, and survives deploys.
2. **Preserved user behaviour** — Existing `agentsfleet schedule` commands and dashboard controls keep working without external QStash credentials or a manual `/sync` button.
3. **Optimal-way check** — Storing timers directly in PostgreSQL beside `thread.turns` removes two-system sync drift; the gap is adding `thread.timers` and `TimerDispatcher`.
4. **Rebuild-vs-iterate** — In-place replacement of QStash inside `afd_cron` plus targeted lock and liveness fixes before `M266_002`'s schema evolution.
5. **What we build** — Hot-lock and `fillfactor` fixes, `thread.timers` + `TimerDispatcher`, atomic early-cancel, jittered native crons with caps, PR check aggregation, and ten liveness fixes.
6. **What we do NOT build** — External webhook scheduler adapters or subagent messaging (`M266_004`).
7. **Fit with existing features** — Feeds directly into `M266_002` (host-connection reaps) and `M266_004` (subagent arrivals cancel armed timers) without breaking turn idempotency.
8. **Surface order** — API and runner verb first, paired with minimal CLI and Web App cleanup removing `:sync` and QStash fields.
9. **Dashboard restraint** — Hide internal system timers (`wait_recheck`, `lease_reaper`, sweeps) from user lists; show only fleet schedules and armed agent timers.
10. **Confused-user next step** — Cap refusals (`UZ-SCHED-009`, `UZ-SCHED-003`) return RFC 7807 `user_message` explaining the limit and naming `agentsfleet schedule list`.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** Five sequential Sections covering lock stabilization (§1), durable timers (§2), native crons and QStash removal (§3), ten liveness fixes (§4), and end-to-end proof (§5).
- **Alternatives considered:** Keeping QStash with a sync reconciler (rejected: cannot support sub-minute timers, atomic early-cancel, or transactional cascade delete); NATS JetStream delayed messages (rejected: core NATS holds zero durable state per `.orly/LOCAL.md`); merging `fleet.schedules` and `thread.timers` into one table (rejected: conflates user schedule metadata with internal system timers); running `lease_reaper` outside `thread.timers` (rejected: duplicates multi-replica sleep/claim logic).
- **Risks & limits:** Debouncing `af.timers.wake` at 100ms prevents multi-replica wake storms; capping claims at 64 rows per batch keeps transactions short; skipping missed cron ticks prevents post-downtime floods.
- **Patch-vs-refactor verdict:** a **refactor** of `afd_cron` paired with surgical liveness fixes, removing distributed sync state cleanly before launch.

## Discovery (consult log)

- **Consults** — Runtime and domain audits on `main` (`9b5221cd4`, Dec 07, 2026).
  > Owner (Indy, Dec 07, 2026 19:20 IST [13:50 UTC]): "2. Track 1 - Okay so we get rid of qstash to our own timers persisted in postgres?" — context: approved replacing Upstash QStash with native PostgreSQL timers and crons in `M266_001`.
  > Owner (Indy, Dec 07, 2026 19:20 IST [13:50 UTC]): "Decsions 4: Sequence 1 - why not make the max_connections to 100 / Second spec Yes / Third spec - Yes / See if you can do it in 1 spec" — context: approved scaling `max_connections` up to 100 alongside lock fixes and structuring Milestone `M266`.
- **Model reviews** — Elephant-Goldfish Model (EGM) review by `gemini-3-pro` (`research` subagent, Dec 07, 2026): 11 Blockers, 9 Majors, 6 Nits; 26 of 26 resolved (corrected paths, `UZ-SCHED-009`, `RunCache` partitioning, out-of-tx `wait_recheck`, `TimerHandler` layering, `SQL-ORDER`/`STS`/`daemon` field, `u64` fence, `integration_*` lane names, root-wide QStash sweep, all 10 liveness Dimensions, and `DOC-02`/`05`/`10` prose). Contested: none.
- **Open blockers** — none.
- **Deferrals and transfers** — none.
- > Owner (Indy, Dec 07, 2026: 10:34 PM IST (05:04 PM UTC)): "2. Track 1 - Okay so we get rid of qstash to our own timers persisted in postgres?" — context: Approved replacing Upstash QStash with native PostgreSQL timers and crons in M266_001.
- > Owner (Indy, Dec 07, 2026: 11:07 PM IST (05:37 PM UTC)): "If you remove qstash, then ensure the containers in tests are removed too. and you build fake monitor/schedulers for testing..." — context: Remove QStash containers from docker-compose/test-infra/local-dev scripts and ship deterministic fake clock/scheduler/monitor test harnesses in afd_cron/src/testing/.
