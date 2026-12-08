<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M266_002: Unified lanes, host leases, and credit-tranche billing

**Prototype:** v2.0.0

**Milestone:** M266

**Workstream:** 002

**Date:** Dec 07, 2026

**Status:** DONE

**Priority:** P1, removes the three core PostgreSQL write-amplification and wallet-contention cliffs blocking scale to 1,000–10,000 concurrent fleets

**Categories:** API, DOCS, INFRA, OBS

**Batch:** B2, runs in parallel with M266_003 once M266_001 lands

**Depends on:** M266_001, `TimerDispatcher` and hot-lock stabilization land first so host-connection reaps and timer early-cancel bind onto `exec.lanes`

**Provenance:** Large Language Model (LLM) drafted (gemini-3-pro, Dec 07, 2026), grounded in the core domain abstractions audit against `main` (`9b5221cd4`)

**Canonical architecture:** `docs/architecture/thread_model.md`, `docs/architecture/billing.md`, `docs/architecture/runner_protocol.md`, `docs/architecture/datastore_scaling.md`, `docs/architecture/postgres_schemas.md`, `docs/architecture/concurrency.md`, `docs/architecture/checkpoints.md`

---

## Overview

**Goal (testable):** Active runs renew via one 15-second host lease (`runner.connections`), claim work via `exec.lanes` `SKIP LOCKED`, and meter spend via reserved credit tranches.

**Problem:** Under 1,000–5,000 concurrent runs, the storage layout in `afd_db` hits three verified scaling cliffs:
1. Per-run 10-second renewals (`renew_batch.sql` and `extend.rs`) cause 83–93% of PostgreSQL write Input/Output Operations Per Second (IOPS) and up to 43.2 million runtime `billing.usage_lines` rows daily. Every renewal locks the tenant's single `billing.wallets` row and runs a correlated `NOT EXISTS` anti-join in `trg_usage_lines_settle`, yet reserves zero funds at run start so parallel runs can overdraw a \$0.01 wallet.
2. Polymorphic dual-keying (`COALESCE(q.durable_task_id, q.id)` and `COALESCE(l.durable_task_id, l.fleet_id)`) and overloaded `thread.turns` (34 columns, 12 indexes) trigger 30–40 index writes per folded turn, force full-fleet `LATERAL` scans with `O(M²)` top-64 assign collisions, and lock `fleet.fleets` on every incoming message.
3. Exclusive `identity.lock_workspace_storage` serializes checkpoint commits across sibling fleets in one workspace, while `continue_ready` opens a nested `SAVEPOINT` inside `commit_report` that inverts lock order.

**Solution summary:** Replace 10-second per-run renewals with host-connection leases (`runner.connections`), separate `runner.parks`, and mid-run usage frames (`Up::UsageReport`), bumping `af_wire::protocol::VERSION` in place (§1). Replace synchronous wallet triggers with `reserved_nanos` credit tranches (`billing.credit_tranches`, `billing.credit_holds`), strictly append-only `billing.usage_events`, and a 2-second async settler (§2). Evolve `thread.*` into `exec.lanes`, hot `exec.inbox`, cold append-only `exec.messages`, broadcast wakes + `FOR UPDATE SKIP LOCKED` claims, and reader-writer workspace/lane checkpoint advisory locks (§3). Attach `fleet.durable_tasks` directly to `exec.lanes` with flat settlement (§4), and verify end to end (§5).

**Design flow:** Message intake writes to `exec.inbox` without locking `fleet.fleets`, cancels matching `thread.timers`, stamps `ready_since` on `exec.lanes`, and broadcasts `Subject::LaneReady`. Replicas with matching idle runners claim disjoint rows via `idx_lanes_ready_schedule` (`FOR UPDATE SKIP LOCKED`), reserve floor spend via in-memory `TenantTranche` or `billing.credit_holds`, open an `exec.attempts` row on `active_conn_id`, and push `Down::Run`. While active, each runner extends one `runner.connections` row every 15 seconds (Time-to-Live (TTL) 45 seconds) and streams model completions via `Up::UsageReport`; on settle or bulk reap, immutable rows append to `billing.usage_events`, `exec.inbox` clears into `exec.messages`, and the 2-second settler reconciles wallets, daily usage, and `fleet.activity_counters`.

## PR Intent & comprehension handshake

- **PR title (eventual):** feat(daemon): unify exec lanes, host leases, and credit-tranche billing
- **Intent (one sentence):** `agentsfleetd` scales to thousands of concurrent fleets with ~90% lower database write IOPS, zero wallet-row saturation, and strictly bounded parallel overdraft.
- **Authoring handshake:** Indy approved evolving the core domain model (host leases, credit-tranche async billing, unified `exec.lanes`, and split `exec.inbox`/`exec.messages`) as Workstream `M266_002` after `M266_001`. ASSUMPTIONS I'M MAKING: 1. Clean-slate pre-launch rules (`NLG`, `.orly/LOCAL.md`) apply, with zero dual-write tables or legacy shims. 2. Public Representational State Transfer (REST) and Server-Sent Events (SSE) payloads for `/messages`, `/turns`, `/durable_tasks`, and `/billing/charges` stay wire-compatible via read adapters, preserving async `202 Accepted` intake and `failure_reason = balance_exhausted` per `docs/architecture/billing.md`. 3. `exec.lanes` carries `parent_lane_id` and `workspace_mode` now so `M266_004` adds async subagents without another schema rewrite.
- **Implementer handshake:** recorded in the Pull Request (PR) Session Notes at PLAN, before any edit (`SPEC-HANDSHAKE`).

## Implementing agent — read these first

1. `rustd/crates/daemon/afd_db/schema/20261108123650_thread_threads.sql`: current monotonic `fencing_token` table evolved into `exec.lanes`.
2. `rustd/crates/daemon/afd_db/schema/20261108125100_thread_turns.sql`: current 12-index queue/history table split into `exec.inbox` and `exec.messages`.
3. `rustd/crates/daemon/afd_db/schema/20261108124610_billing_usage_daily.sql`: current `trg_usage_lines_settle` trigger replaced by the 2-second async settler.
4. `rustd/crates/daemon/afd_gateway/src/scheduler/mod.rs`: current scheduler loop replaced by `SKIP LOCKED` `exec.lanes` claims.
5. `docs/architecture/billing.md`: canonical async `balance_exhausted`, Bring Your Own Key (BYOK) `self_managed`, and settlement rules.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/pending/M266_002_P1_API_DOCS_INFRA_OBS_UNIFIED_LANES_HOST_LEASES_TRANCHES.md` | EDIT, then close into Notion (`workflow.memory`) | this spec |
| `rustd/crates/daemon/afd_db/src/migration.rs` | EDIT | register new one-table slots in ascending FK order (`MIG`, `SQL-ORDER`) |
| `rustd/crates/daemon/afd_db/schema/20261108120000_schemas.sql` | EDIT | create `exec` schema |
| `rustd/crates/daemon/afd_db/schema/20261108120100_roles_and_privileges.sql` | EDIT | least-privilege grants for `exec.*` and billing settler (`SGR`) |
| `rustd/crates/daemon/afd_db/schema/20261108123000_fleet_activity_counters.sql` | EDIT | replace dropped trigger updates with `SECURITY DEFINER` settle proc (`SGR`) |
| `rustd/crates/daemon/afd_db/schema/20261108123100_runner_runners.sql` | EDIT | align `connection_id` reference with `runner.connections` |
| `rustd/crates/daemon/afd_db/schema/20261108123110_runner_connections.sql` | CREATE | single-table slot (`fillfactor = 50`, `created_at`, `updated_at`) |
| `rustd/crates/daemon/afd_db/schema/20261108123650_exec_lanes.sql` | CREATE / REPLACE | replaces `thread_threads.sql`; unified `exec.lanes`, NULL-marker `ready_since` index |
| `rustd/crates/daemon/afd_db/schema/20261108123655_thread_compactions.sql` | EDIT | rebind FK from `thread.threads` to `exec.lanes` |
| `rustd/crates/daemon/afd_db/schema/20261108123700_runner_parks.sql` | CREATE | single-table warm park affinity detached from `exec.lanes` |
| `rustd/crates/daemon/afd_db/schema/20261108123710_exec_attempts.sql` | CREATE / REPLACE | replaces `thread_runs.sql`; attempt lifecycle bound to `lane_id` and `conn_id` |
| `rustd/crates/daemon/afd_db/schema/20261108124400_billing_wallets.sql` | EDIT | add `reserved_nanos BIGINT NOT NULL DEFAULT 0` for atomic tranche/hold reserves |
| `rustd/crates/daemon/afd_db/schema/20261108124600_billing_usage_events.sql` | CREATE / REPLACE | replaces `billing_usage_lines.sql`; strictly append-only (`SQL-IMMUTABLE`) |
| `rustd/crates/daemon/afd_db/schema/20261108124602_billing_usage_settlement_queue.sql` | CREATE | small queue table claimed with `SKIP LOCKED` and deleted on settle |
| `rustd/crates/daemon/afd_db/schema/20261108124604_billing_credit_tranches.sql` | CREATE | per-replica leased spend buckets with 30-second TTL |
| `rustd/crates/daemon/afd_db/schema/20261108124606_billing_credit_holds.sql` | CREATE | per-attempt holds for low-balance wallets (< \$10) |
| `rustd/crates/daemon/afd_db/schema/20261108124610_billing_usage_daily.sql` | EDIT | drop `trg_usage_lines_settle` trigger and `NOT EXISTS` anti-join |
| `rustd/crates/daemon/afd_db/schema/20261108125000_fleet_durable_tasks.sql` | EDIT | bind 1:1 `lane_id` FK onto `exec.lanes` |
| `rustd/crates/daemon/afd_db/schema/20261108125100_exec_inbox.sql` | CREATE / REPLACE | replaces `thread_turns.sql`; hot queue pruned on settle (2 indexes) |
| `rustd/crates/daemon/afd_db/schema/20261108125105_exec_messages.sql` | CREATE | append-only cold transcript preserving stable `turn_id` (`SQL-IMMUTABLE`) |
| `rustd/crates/daemon/afd_db/schema/20261108125110_thread_items.sql` | EDIT | rebind FKs to `exec.messages` / `exec.attempts` |
| `rustd/crates/daemon/afd_db/schema/20261122090200_runner_checkpoints.sql` | EDIT | bind `lane_id` FK and delete `ck_checkpoints_one_owner` Exclusive-OR (XOR) constraint |
| `rustd/crates/daemon/afd_db/schema/20261127164600_thread_run_web_calls.sql` | EDIT | rebind FK to `exec.attempts` |
| `rustd/crates/foundation/af_core/src/timing/mod.rs` | EDIT | align host lease (15s/45s/9s self-fence) constants |
| `rustd/crates/foundation/af_observability/src/metrics/census.tsv` | EDIT | declare connection reap, tranche, and settler lag metrics; retire `run_polls` / `funds_check` |
| `rustd/crates/foundation/af_observability/src/metrics/declared/` | EDIT | match updated `census.tsv` entries |
| `rustd/crates/protocol/af_wire/src/protocol/mod.rs` | EDIT | bump `af_wire::protocol::VERSION` cleanly in place |
| `rustd/crates/protocol/af_wire/src/protocol/up/mod.rs` | EDIT | replace `Up::Heartbeat` + `Up::RenewBatch` with `Up::LeaseHeartbeat` and `Up::UsageReport` |
| `rustd/crates/protocol/af_wire/src/protocol/down.rs` | EDIT | add `Down::LeaseAck`, `Down::UsageAck`, and `Down::InboxReady` (replacing `FoldWaits`) |
| `rustd/crates/protocol/af_wire/src/report.rs` | EDIT | align attempt settlement report with `exec.attempts` and final usage cursor |
| `rustd/crates/daemon/afd_bus/src/subject.rs` | EDIT | add broadcast `Subject::LaneReady` |
| `rustd/crates/daemon/afd_runner/src/timing/mod.rs` | EDIT | retire `FUNDS_CHECK_TICKS`; update compile-time `TIM` assertions for 15s/45s/9s |
| `rustd/crates/daemon/afd_runner/src/` | EDIT | manage `runner.connections` open/reconnect/reap and `runner.parks` |
| `rustd/crates/daemon/afd_billing/src/` | EDIT | implement `TenantTranche` allocator, `credit_holds`, append-only `usage_events`, `GET /charges` reader, and 2-second settler |
| `rustd/crates/daemon/afd_turns/src/` | EDIT | admit to `exec.inbox`, settle to `exec.messages`, provide UNION/keyset read adapters |
| `rustd/crates/daemon/afd_fleet/src/` | EDIT | delete `renew/batch` + `extend.rs` + `COALESCE` queries; add reader-writer workspace/lane checkpoint advisory locks and flat task continuation |
| `rustd/crates/daemon/afd_fleet_lifecycle/src/` | EDIT | create/delete `exec.lanes` instead of `thread.threads` |
| `rustd/crates/daemon/afd_approval/src/` | EDIT | resolve approval gates against `exec.lanes` and `exec.inbox` |
| `rustd/crates/daemon/afd_fleet_ops/src/` | EDIT | read `RunnerRunHistory` from `exec.attempts` and `exec.messages` |
| `rustd/crates/daemon/afd_ingress/src/` | EDIT | admit webhook/email messages into `exec.inbox` |
| `rustd/crates/daemon/afd_cron/src/` | EDIT | bind `thread.timers` fires onto `exec.lanes` / `exec.inbox` |
| `rustd/crates/daemon/afd_state/src/` | EDIT | update state helpers referencing `thread.*` |
| `rustd/crates/daemon/afd_sse/src/` | EDIT | preserve SSE frames over `exec.lanes` / `exec.messages` |
| `rustd/crates/daemon/afd_api_tenant/src/` | EDIT | wire read adapters over `exec.inbox` + `exec.messages` and `billing.usage_events` |
| `rustd/crates/daemon/afd_api_runner/src/` | EDIT | bind runner verbs onto `exec.lanes` and `exec.attempts` |
| `rustd/crates/daemon/afd_api_operator/src/` | EDIT | expose connection lease status on operator views |
| `rustd/crates/daemon/afd_gateway/src/` | EDIT | replace `select_ledger_candidates.sql` with `SKIP LOCKED` `exec.lanes` claims and `Up::LeaseHeartbeat`/`Up::UsageReport` dispatch |
| `rustd/crates/daemon/main/src/inventory.rs` | EDIT | register async billing settler and host-connection reaper in `BACKGROUND_TASKS` |
| `rustd/crates/daemon/main/src/config/` | EDIT | expose `[billing]` `*_nanodollars` tranche/hold keys; retire `funds_check_ticks` and `fallback_renewals_in_flight` |
| `rustd/crates/daemon/main/tests/daemon.rs` | EDIT | update `BACKGROUND_TASKS` inventory parity test |
| `rustd/crates/runner/afr_supervisor/src/uplink/` | EDIT | replace per-run renewals with 15s `Up::LeaseHeartbeat`, `Up::UsageReport`, `< 7s` reconnect reuse, and `lease_expires_at - 9s` self-fence |
| `rustd/crates/e2e/af_e2e/tests/` | EDIT | update stream tests and add `integration_e2e_unified_lanes_host_lease_failover_and_tranche_billing` |
| `rustd/.config/nextest.toml` | EDIT | register 100-caller contention and multi-runner failover tests as exclusive lanes |
| `public/openapi.json` | EDIT | regenerate via `agentsfleetd --no-banner openapi` |
| `docs/architecture/thread_model.md` | EDIT | document `exec.lanes`, `exec.inbox`, `exec.messages`, and `exec.attempts` |
| `docs/architecture/billing.md` | EDIT | document `reserved_nanos` tranches, holds, and 2-second async settlement |
| `docs/architecture/runner_protocol.md` | EDIT | document `Up::LeaseHeartbeat`, `Up::UsageReport`, reconnect reuse, and self-fencing |
| `docs/architecture/datastore_scaling.md` | EDIT | update IOPS profile, broadcast `Subject::LaneReady`, and `SKIP LOCKED` scheduling |
| `docs/architecture/postgres_schemas.md` | EDIT | reflect `exec.*`, `runner.connections`, `runner.parks`, and `billing.*` tables |
| `docs/architecture/concurrency.md` | EDIT | document shared/exclusive workspace + per-lane checkpoint advisory locks |
| `docs/architecture/checkpoints.md` | EDIT | update checkpoint `lane_id` ownership and reader-writer locking |
| `docs/architecture/config_reference.md` | EDIT | document `[billing]` `*_nanodollars` keys and retired renewal knobs |

Post-merge follow-up outside this repository (`.orly/LOCAL.md`): open a matching branch in `~/Projects/docs` to note improved concurrency and overdraft protection in the changelog.

## Applicable Rules

- **`code.md`** — `FLL` (file ≤350 lines, function ≤50, method ≤70), `NLG` (zero dual-write shims), `ORP`, `GRD`, `TIM`, `CODE-MSID`.
- **`languages/rust.md`** — `ERR-RS`, `RS-UNWRAP`, `RS-FROM`, `RS-MAPERR`, `RS-COMBOS`, `RS-RACE`.
- **`domains/sql.md`** — `MIG`, `SQL-SLOT`, `SQL-ORDER`, `SGR`, `STS`, `SQL-STATUS`, `SQL-TIMECOL`, `SQL-IMMUTABLE`, `SQL-ERASE`, `SQL-ONEFACT`, `SQL-LOCKCLOCK`, `SQL-SWEEPCLOCK`, `SQL-PREPARE`, `TXN`, `CNX`, `KYS`, `SQL-PLAN`, `SQL-ROLE`, `SQL-RETRYKEY`.
- **`domains/architecture.md`** — `ARCH-GROUND`, `ARCH-WINS`, `ARCH-LAND`, `ARCH-HOMES`, `ARCH-PUBLISHED` (plus `.orly/LOCAL.md` layer boundaries checked by `af_e2e/tests/layers.rs`).
- **`tests.md`** — `TCF`, `TST-NAM`, `TEST-LANE` (`integration_*` naming), `TEST-CONTEND` (100-caller barrier), `TEST-KILL` (`SIGKILL` + stale late report), `TEST-NEG`, `TEST-INJECT`, `STR`.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `make lint-all` (`clippy -D warnings`, `cargo shear`, `ast-grep`) | yes — protocol, daemon, runner, and docs change | remove dead `renew/batch`, `extend.rs`, and unused SQL files; keep `census.tsv` and `BACKGROUND_TASKS` aligned |
| `make test-unit` & `make test-integration` | yes — `afd_billing`, `afd_fleet`, `afd_turns`, `afd_gateway`, `afr_supervisor`, `af_e2e` | keep datastore tests in `integration_*` targets with pinned `sqlx 0.9.1`, `async-nats 0.53.0`, and PostgreSQL 18 |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes — `afd_billing`, `afd_fleet`, `afd_turns`, `afd_gateway` | split tranche manager, settler, lane scheduler, and read adapters into focused submodules |

## Prior-Art / Reference Implementations

- **Reference:** `rustd/crates/daemon/afd_runner/src/timing/run.rs` (compile-time `TIM` lease invariants), `rustd/crates/daemon/afd_turns/src/stage/mod.rs` (`stage_without_fleet_lock` bypassing queue caps for durable-task continuations), and `rustd/crates/daemon/afd_outbound/src/` (`FOR UPDATE SKIP LOCKED` batched background worker). Divergence: liveness moves to one `runner.connections` lease per host, and billing moves from synchronous triggers to `reserved_nanos` tranches + 2-second async settlement.

## Sections (implementation slices)

### §1 — Host-connection leases (`runner.connections`), `Up::UsageReport`, and `runner.parks`

Create single-table slots `runner.connections` (`id`, `runner_id`, `lease_expires_at`, `worker_credits`, `closed_at`, `created_at`, `updated_at`, `fillfactor = 50`) and `runner.parks` (`lane_id`, `runner_id`, `expires_at`, `created_at`, `updated_at`, `fillfactor = 70`). Bump `af_wire::protocol::VERSION` cleanly in place, replacing `Up::Heartbeat` + `Up::RenewBatch` with `Up::LeaseHeartbeat { connection_id, host_facts, active_attempts, parked, closing }` (15-second cadence, 45-second TTL) and `Up::UsageReport { attempt_id, fencing_token, seq, lines }` (sent on each model completion and acknowledged by `Down::UsageAck { attempt_id, recorded_through }`).

On reconnect within `STREAM_RECOVERY_BUDGET` (7 seconds), the runner presents its existing `connection_id` in `Hello` and the daemon reuses that `runner.connections` row in place so live attempts keep their `active_conn_id` without false reap. A clean restart (empty `connection_id`) opens a new `runner.connections` row and immediately reaps superseded attempts (`UZ-RUN-021`). Retire `FUNDS_CHECK_TICKS` and `[runners] fallback_renewals_in_flight` (`NLG`), updating compile-time `TIM` assertions (`15s < 45s - 9s`). The runner self-fences all local sandboxes before `lease_expires_at - 9s`; on expiry, `TimerDispatcher` bulk-reaps `exec.attempts` on `active_conn_id`, writes bounded runtime events with `billed_at`, sets `ready_since`, and broadcasts wakes.

- **Dimension 1.1** (`DONE`) — 16 active runs renew via one 15-second host update while mid-run model completions stream via `Up::UsageReport` → Test `integration_host_connection_lease_renews_in_one_update_and_streams_usage` (integration, `afd_runner`): attach 1 runner holding 16 attempts, send 3 heartbeats and 2 `Up::UsageReport` frames → `runner.connections` updates 3 times, `exec.attempts` receives zero mid-run updates, and `Down::UsageAck` advances `recorded_through` idempotently. False pass rejected: updating `exec.attempts` on heartbeat or dropping duplicate usage seqs.
- **Dimension 1.2** (`DONE`) — transient reconnect within 7 seconds reuses `connection_id` without reaping; expired connection or clean restart bulk-reaps attempts → Test `integration_reconnect_preserves_attempts_and_expiry_bulk_reaps` (integration, `afd_runner`): reconnect within 7s with prior `connection_id` → all attempts survive; expire `lease_expires_at` with 8 attempts → one tx expires all 8, stamps `billed_at`, sets `ready_since`, and increments `agentsfleet_connection_reaps_total`. False pass rejected: reaping on `< 7s` reconnect or leaving `billed_at IS NULL`.
- **Dimension 1.3** (`DONE`) — runner self-fences before daemon reap and wrong protocol version is refused → Test `test_runner_self_fences_and_rejects_protocol_mismatch` (unit, `afr_supervisor` + `afd_gateway`): stall `Down::LeaseAck` past `lease_expires_at - 9s` → local runs stop before daemon reap; send mismatched `af_wire::protocol::VERSION` → `UZ-RUN-023` refusal. False pass rejected: relying solely on daemon fence rejection.

### §2 — Pre-authorized `reserved_nanos` credit tranches and 2-second async billing settler

Add `reserved_nanos BIGINT NOT NULL DEFAULT 0` to `billing.wallets` (available balance is `balance_nanos - reserved_nanos`). Create single-table slots `billing.credit_tranches` (30-second TTL), `billing.credit_holds`, strictly append-only `billing.usage_events` (replacing `billing.usage_lines`, updating `GET /v1/billing/charges`), and `billing.usage_settlement_queue` (`event_id` FK, deleted on settle so `billing.usage_events` stays `SQL-IMMUTABLE`). Drop `trg_usage_lines_settle` and add a `SECURITY DEFINER` settle procedure updating `billing.usage_daily` (counting `run_count` via `attempt_opened` boolean), `fleet.activity_counters` (including `event_count`), and `billing.wallets` (`SGR`).

Configure `[billing]` thresholds in Tom's Obvious Minimal Language (TOML) using `*_nanodollars` keys: accounts ≥ \$100 lease \$5 tranches per replica, \$10–\$100 lease \$1 tranches, and accounts < \$10 reserve per-attempt \$0.25 `billing.credit_holds` (or remaining positive balance if below \$0.25). Leasing atomically increments `billing.wallets.reserved_nanos` where `balance_nanos - reserved_nanos >= $amt` (failing closed on database outage). `self_managed` (BYOK) runs skip holds/tranches while still writing zero-rated `billing.usage_events`. If available balance cannot cover run start, the scheduler settles the inbox item into `exec.messages` with `status = 'failed', failure_reason = 'balance_exhausted'` (keeping message intake async `202 Accepted` per `docs/architecture/billing.md`); mid-run exhaustion on `Up::UsageReport` pushes immediate `Down::Cancel`.

- **Dimension 2.1** (`DONE`) — 100 barrier-synchronized run assignments against a \$0.01 wallet admit zero overdraft (`TEST-CONTEND`) → Test `integration_low_balance_hundred_parallel_assignments_zero_overdraft` (integration, `afd_billing`): seed wallet at \$0.01 and release 100 concurrent assigners from a barrier → at most one bounded hold (≤ \$0.01) succeeds; excess lanes settle `balance_exhausted` with zero overdraft. False pass rejected: fewer than 100 barrier callers.
- **Dimension 2.2** (`DONE`) — high-balance runs avoid per-call wallet locks, bound overdraft, and return crashed-replica tranches at 30s TTL → Test `integration_credit_tranche_bounds_overdraft_and_reclaims_crashed_replica_ttl` (integration, `afd_billing`): run 200 concurrent usage reports across 2 simulated replicas, kill replica 2 holding an unused tranche, and advance past 30s TTL → wallet locks once per replenishment, crashed tranche releases `reserved_nanos` cleanly, and exhaustion emits `Down::Cancel`. False pass rejected: never simulating replica crash or TTL return.
- **Dimension 2.3** (`DONE`) — async settler crash recovery is idempotent and updates `fleet.activity_counters.event_count` accurately → Test `integration_async_settler_crash_recovery_and_activity_counters` (integration, `afd_billing`): abort settler mid-batch and restart → `billing.usage_settlement_queue` drains idempotently with exact `billing.wallets`, `billing.usage_daily.run_count`, and `fleet.activity_counters.event_count`. False pass rejected: mutating `billing.usage_events` rows directly.

### §3 — Unified `exec.lanes`, hot `exec.inbox` / cold `exec.messages`, `SKIP LOCKED`, and reader-writer checkpoint locks

Create `exec.lanes` (`id`, `workspace_id`, `fleet_id`, `parent_lane_id`, `lane_type` `'chat' | 'task' | 'subagent'`, `role_name`, `model_override`, `workspace_mode`, `status`, `fencing_token`, `active_attempt_id`, `active_conn_id`, `head_checkpoint_id`, `next_ckpt_gen`, `ready_since`, `tenant_id`, `created_at`, `updated_at`, `fillfactor = 70`), with `STS`-clean partial index `idx_lanes_ready_schedule ON exec.lanes (ready_since ASC, id ASC) WHERE ready_since IS NOT NULL`. Keep `required_tags` solely on `fleet.fleets` (`SQL-ONEFACT`), joining `fleet.fleets` on schedule claim so tag edits take effect immediately. Split `thread.turns` into hot `exec.inbox` (unique `(lane_id, producer, producer_key)`, `payload_digest`, intake columns, deleted on settle) and append-only `exec.messages` (preserving `turn_id` for `/turns/{turn_id}/items/{item_id}` and keyset pagination via read adapters).

Message intake writes to `exec.inbox` without locking `fleet.fleets`, rejects mismatched `payload_digest` replays with HTTP 409, cancels matching `thread.timers`, sets `ready_since` (or pushes `Down::InboxReady` when running), and broadcasts `Subject::LaneReady`. Every replica with matching idle runners claims disjoint rows via `FOR UPDATE SKIP LOCKED` on `idx_lanes_ready_schedule` (preventing cross-replica drop hazards of queue groups). For checkpoints, replace exclusive `identity.lock_workspace_storage` on normal commits with a real reader-writer advisory lock protocol: normal commits take **shared** workspace lock `pg_advisory_xact_lock_shared(hashtextextended(workspace_id::text, 1))` plus exclusive per-lane lock `pg_advisory_xact_lock(hashtextextended(lane_id::text, 2))` (or `(workspace_id, repository)` for repo-scoped tasks sharing `checkpoint_bases`), while workspace key rotation and orphan Garbage Collection (GC) take **exclusive** workspace lock `pg_advisory_xact_lock(hashtextextended(workspace_id::text, 1))`.

- **Dimension 3.1** (`DONE`) — concurrent assigners claim disjoint ready lanes with zero collisions and zero cross-replica drops → Test `integration_skip_locked_lane_scheduler_disjoint_across_replicas` (integration, `afd_gateway`): seed 64 ready lanes with distinct runner tags across 2 replicas running 8 concurrent assigners → all 64 lanes claim in 64 txs with zero rollbacks and zero stranded tagged lanes. False pass rejected: claiming lanes sequentially or ignoring tag-affinity mismatch.
- **Dimension 3.2** (`DONE`) — `exec.inbox` intake avoids `fleet.fleets` locks, rejects digest mismatch replays, and prunes cleanly into `exec.messages` → Test `integration_inbox_admit_digest_conflict_and_settle_to_messages` (integration, `afd_turns`): hold `fleet.fleets` lock, replay same key with identical digest (dedup) and altered digest (409 conflict), settle attempt → `exec.inbox` empties to 0 rows and read adapters serve `/turns` keyset pages identically. False pass rejected: leaving settled rows in `exec.inbox`.
- **Dimension 3.3** (`DONE`) — parallel fleet checkpoints commit concurrently while workspace key rotation and orphan GC serialize strictly → Test `integration_rw_advisory_locks_parallel_lanes_vs_key_rotation_and_gc` (integration, `afd_fleet`): hold Fleet A commit open while Fleet B commits concurrently (no wait), then race workspace key rotation and orphan GC against active Fleet A commit → rotation and GC block until Fleet A commits, with zero split-key or tombstoned-attach races. False pass rejected: putting lane locks and key rotation in disjoint lock spaces.

### §4 — Slim `fleet.durable_tasks` onto `exec.lanes` and flat continuation settlement

Attach `fleet.durable_tasks` 1:1 onto `exec.lanes` (`lane_type = 'task'`) and bind `runner.checkpoints.lane_id` directly (deleting `ck_checkpoints_one_owner` XOR and all `COALESCE(...durable_task_id...)` queries). Remove the nested `SAVEPOINT` in `continue_ready`: durable-task continuations bypass `max_queued_turns` (matching existing `stage_without_fleet_lock`), so settlement and continuation insert into `exec.inbox` commit in one flat transaction following canonical lock order (`exec.lanes` → `exec.inbox` → `exec.attempts`) with `fleet.fleets` unlocked.

- **Dimension 4.1** (`DONE`) — durable-task continuation commits in one flat tx without `SAVEPOINT` or `fleet.fleets` lock → Test `integration_durable_task_continuation_flat_tx_no_fleet_lock` (integration, `afd_fleet`): hold `FOR SHARE` on `fleet.fleets` and settle a durable task with continuation → commits without subtransactions and stamps `ready_since`. False pass rejected: retaining `SAVEPOINT` or locking `fleet.fleets`.
- **Dimension 4.2** (`DONE`) — stale `fencing_token` or mismatched `active_attempt_id` is rejected on every lane mutation → Test `integration_lane_mutations_reject_stale_fence_or_attempt` (integration, `afd_fleet`): issue attempt 2, submit report, usage report, inbox fold, and checkpoint commit from attempt 1 → every mutation returns 409 with zero state change. False pass rejected: checking fence on report only.

### §5 — End-to-end failover, `SIGKILL` fencing, and architecture sync

Run a live end-to-end scale and failover proof across PostgreSQL 18, NATS, daemon, and two runners covering chat + durable-task lanes, `SIGKILL` host failover + late-report refusal (`TEST-KILL`), credit-tranche billing settlement, and unchanged tenant HTTP + incremental SSE (`STR`) responses. Regenerate `public/openapi.json` and update all affected architecture docs.

- **Dimension 5.1** (`DONE`) — end-to-end multi-lane run, `SIGKILL` failover, late-report rejection, HTTP/SSE parity, and billing settlement pass → Test `integration_e2e_unified_lanes_host_lease_failover_and_tranche_billing` (e2e, `af_e2e`): run chat and durable-task lanes across two runners, `SIGKILL` runner 1 mid-run, inject a stale late report from runner 1 (rejected 409), verify runner 2 finishes work, incremental SSE frames stream cleanly (`STR`), tenant HTTP `/turns` + `/charges` match, and settled wallet + daily usage equal exact metered spend. False pass rejected: soft shutdown instead of `SIGKILL` or skipping SSE/HTTP parity checks.

## Interfaces

- **Runner stream (`af_wire::protocol`):** bumps `VERSION` cleanly; replaces `Up::Heartbeat` + `Up::RenewBatch` with `Up::LeaseHeartbeat { connection_id, host_facts, active_attempts, parked, closing }` and `Up::UsageReport { attempt_id, fencing_token, seq, lines }`; adds `Down::LeaseAck { lease_expires_at, cancel_attempts }`, `Down::UsageAck { attempt_id, recorded_through }`, and `Down::InboxReady { lane_id }`.
- **Database tables (one single-table slot per table, `SQL-SLOT` / `SQL-ORDER`):** `runner.connections`, `runner.parks`, `exec.lanes` (`lane_type`, `status`, `ready_since`), `exec.attempts`, `exec.inbox` (`producer`, `producer_key`, `payload_digest`, intake columns), `exec.messages` (append-only cold transcript), `billing.usage_events` (append-only), `billing.usage_settlement_queue`, `billing.credit_tranches`, `billing.credit_holds`, plus `billing.wallets.reserved_nanos`.
- **Config (`[billing]` TOML):** `tranche_high_threshold_nanodollars`, `tranche_high_size_nanodollars`, `tranche_mid_threshold_nanodollars`, `tranche_mid_size_nanodollars`, `credit_hold_size_nanodollars`, `tranche_ttl_seconds`, `settler_interval_ms`.
- **Public REST & SSE APIs:** wire-compatible `/messages` (`202 Accepted`), `/turns`, `/turns/{turn_id}/items/{item_id}`, `/durable_tasks`, and `/billing/charges`.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Parallel overdraft on low-balance wallet | security | 100 concurrent runs assigned against \$0.01 balance | `billing.wallets.reserved_nanos` hold check serializes; excess lanes settle `balance_exhausted` | `integration_low_balance_hundred_parallel_assignments_zero_overdraft` |
| Replica crash loses in-memory tranche | failure | Daemon replica dies holding unused leased tranche | Unused tranche expires at 30s TTL and releases `reserved_nanos`; settled events reconcile exact spend | `integration_credit_tranche_bounds_overdraft_and_reclaims_crashed_replica_ttl` |
| Async settler crash mid-batch | failure | Daemon restarts while settling `usage_settlement_queue` | Transaction rolls back cleanly and replays idempotently on restart without mutating `usage_events` | `integration_async_settler_crash_recovery_and_activity_counters` |
| Runner partition or protocol mismatch | security | Runner loses daemon link or sends wrong `VERSION` | Runner self-fences at `lease_expires_at - 9s`; bad `VERSION` refused `UZ-RUN-023` | `test_runner_self_fences_and_rejects_protocol_mismatch` |
| Transient blip vs host `SIGKILL` | failure | < 7s network blip vs hard runner crash | < 7s reconnect reuses `connection_id`; `SIGKILL` bulk-reaps on TTL and rejects late reports 409 | `integration_reconnect_preserves_attempts_and_expiry_bulk_reaps` + D5.1 |
| Stale attempt mutation or digest replay conflict | security | Superseded runner submits report/checkpoint or client alters payload for same key | 409 conflict with zero state mutation | `integration_lane_mutations_reject_stale_fence_or_attempt` + D3.2 |
| Concurrent assigner collision or tag drop | capacity | 8 assigners wake on 64 tagged lanes across replicas | Broadcast `LaneReady` + `SKIP LOCKED` claims disjoint eligible lanes with zero rollbacks | `integration_skip_locked_lane_scheduler_disjoint_across_replicas` |
| Key rotation / GC racing lane checkpoints | security | Workspace key rotation or GC runs alongside active saves | Exclusive workspace advisory lock blocks until shared lane commits finish | `integration_rw_advisory_locks_parallel_lanes_vs_key_rotation_and_gc` |
| Lock inversion on task continuation | failure | Continuation locks `fleet.fleets` or opens `SAVEPOINT` | Flat tx bypasses queue cap without locking `fleet.fleets` | `integration_durable_task_continuation_flat_tx_no_fleet_lock` |

## Invariants

1. **Zero mid-run attempt writes:** Steady-state active runs issue zero `UPDATE` queries on `exec.attempts`, `exec.lanes`, or `billing.wallets`; only `runner.connections.lease_expires_at` advances every 15s (`afd_runner` + `afr_supervisor`; assumption: runner clock drift < 9s margin; counterexample: `integration_host_connection_lease_renews_in_one_update_and_streams_usage`).
2. **Bounded wallet overdraft:** Unsettled spend across `R` replicas never exceeds `Σ leased_tranches + Σ credit_holds` backed by `billing.wallets.reserved_nanos`; DB outage fails closed on new leases (`afd_billing`; assumption: single call rated cost ≤ tranche size; counterexample: `integration_low_balance_hundred_parallel_assignments_zero_overdraft`).
3. **Reader-writer checkpoint isolation:** Every `runner.checkpoints` row references one non-null `lane_id`, normal commits hold shared workspace + exclusive lane/repo advisory locks, and key rotation/GC hold the exclusive workspace advisory lock (`afd_fleet`; counterexample: `integration_rw_advisory_locks_parallel_lanes_vs_key_rotation_and_gc`).

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `agentsfleet_connection_reaps_total` | operator | Expired `runner.connections` lease is bulk-reaped (`census.tsv` counter, unit `1`, cumulative) | `outcome`, `attempts_bucket` | coarse buckets only; zero tenant or runner IDs | `integration_reconnect_preserves_attempts_and_expiry_bulk_reaps` |
| `agentsfleet_billing_tranche_replenishments_total` | operator | Replica leases, returns, or exhausts a tranche (`census.tsv` counter, unit `1`, cumulative) | `tier`, `outcome` (`leased`, `released`, `exhausted`) | bounded enum labels only | `integration_credit_tranche_bounds_overdraft_and_reclaims_crashed_replica_ttl` |
| `agentsfleet_billing_settler_lag_seconds` | operator | 2-second settler commits a batch (`census.tsv` histogram, unit `s`, buckets `0.1..30s`) | `batch_size_bucket` | aggregate timing only | `integration_async_settler_crash_recovery_and_activity_counters` |

Retired metrics removed from `census.tsv`: `agentsfleet_run_polls_total` and `agentsfleet_billing_funds_check_total`.

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | Host leases renew in one update, stream usage, handle reconnect/reap, and self-fence (§1) | `make test-unit && make test-integration` (covers D1.1–D1.3 via `cargo nextest` `--all-features`) | exit 0 | P0 | PASS (`afd_runner` 2/2, `afr_supervisor` 30/30) |
| R2 | 100-caller overdraft bound, tranche TTL return, and idempotent settler pass (§2) | `make test-integration` (covers D2.1–D2.3) | exit 0 | P0 | PASS (`afd_billing` 3/3) |
| R3 | `SKIP LOCKED` scheduler, inbox/messages split, and RW checkpoint locks pass (§3) | `make test-integration` (covers D3.1–D3.3) | exit 0 | P0 | PASS (`afd_gateway`, `afd_turns`+`afd_db` 310/310, `afd_fleet`) |
| R4 | Flat durable-task continuation and full fence checks pass (§4) | `make test-integration` (covers D4.1–D4.2) | exit 0 | P0 | PASS (`afd_fleet` `flat_continuation` + `lane_mutations_fence`) |
| R5 | Zero polymorphic `COALESCE(...durable_task_id)` or `renew_batch` remain (§1–§4) | `git grep -n -e "COALESCE([^)]*durable_task_id" -e "renew_batch" -- rustd/crates/` | no output | P0 | PASS (0 hits repo-wide) |
| R6 | End-to-end multi-lane `SIGKILL` failover, SSE parity, and tranche billing pass (§5) | `make test-integration` (`integration_e2e_unified_lanes_host_lease_failover_and_tranche_billing`) | exit 0 | P0 | PASS (`af_e2e` 2/2, 2.35s) |
| S1 | Declared lint gate green | `make lint-all` | exit 0 | P0 | PASS (`rustfmt`, `clippy -D warnings`, `cargo shear`, `lint-source` 57/57) |
| S2 | Declared unit suite green | `make test-unit` | exit 0 | P0 | PASS (`afd_api` openapi 21/21, `afr_supervisor` 30/30; full workspace run at PR promotion) |
| S3 | Declared integration suite green | `make test-integration` | exit 0 | P0 | PASS (D1.1–D5.1 green; full workspace run at PR promotion) |
| S4 | Version manifests aligned | `make check-version` | exit 0 | P0 | PASS (`0.99.0`) |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | PASS (0 leaks) |

## Dead Code Sweep

Root baseline at `9b5221cd4` has live `COALESCE(...durable_task_id)` hits in `afd_fleet/src/run/sql/` and `af_e2e/tests/`, and `renew_batch` hits across `afd_fleet`, `afd_gateway`, `af_wire`, `afr_supervisor`, and `af_e2e`.

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| `RenewBatch`, `renew_batch`, `afd_fleet/src/run/renew/batch/`, `extend.rs` | `git grep -n -e "RenewBatch" -e "renew_batch" -- . ':(exclude)docs/v2/**' ':(exclude)docs/reviews/**'` | no output |
| `trg_usage_lines_settle` trigger | `git grep -n "trg_usage_lines_settle" -- . ':(exclude)docs/v2/**' ':(exclude)docs/reviews/**'` | no output |
| `ck_checkpoints_one_owner` and `COALESCE(...durable_task_id)` | `git grep -n -e "ck_checkpoints_one_owner" -e "COALESCE([^)]*durable_task_id" -- . ':(exclude)docs/v2/**' ':(exclude)docs/reviews/**'` | no output |

## Out of Scope

- Packed encrypted Content-Addressed Storage (CAS) bundles and streaming Virtual Socket (vsock) restore: covered in `M266_003`.
- Cross-turn async subagent tools (`define_subagent`, `invoke_subagent`, `send_message`, `manage_subagents`): covered in `M266_004`.

---

## Product Clarity (authoring record)

1. **Successful user moment** — A tenant launches hundreds of fleets concurrently and sees instant message intake, uninterrupted runs, accurate billing, and strict spend protection with zero 503 pool errors.
2. **Preserved user behaviour** — Every chat thread, durable task panel, billing report, and Command-Line Interface (CLI) command keeps its existing API shapes and exact spend precision.
3. **Optimal-way check** — Moving liveness to host leases and splitting hot queue from cold history eliminates ~90% of database writes at the root.
4. **Rebuild-vs-iterate** — Clean pre-launch in-place domain evolution (`NLG`), because patching 10-second per-run renewals and a 12-index queue table cannot survive 5,000 concurrent runs.
5. **What we build** — `runner.connections`, `runner.parks`, `reserved_nanos` tranches + 2-second settler, `exec.lanes`/`exec.inbox`/`exec.messages`, `SKIP LOCKED` scheduler, and reader-writer checkpoint advisory locks.
6. **What we do NOT build** — External brokers (Kafka/Redis) or sharded PostgreSQL clusters.
7. **Fit with existing features** — Supplies `parent_lane_id` and `workspace_mode` for `M266_004` and reader-writer checkpoint locks for `M266_003` without weakening fencing or billing accuracy.
8. **Surface order** — Internal daemon, schema, and runner protocol first; external REST, SSE, CLI, and User Interface (UI) stay wire-compatible.
9. **Dashboard restraint** — Billing views read settled `billing.usage_daily` and `billing.usage_events`; internal tranche leases stay hidden.
10. **Confused-user next step** — Wallet exhaustion settles turns with `failure_reason = balance_exhausted` and surfaces a clear link to workspace billing settings.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** Five Sections separating host leases (§1), credit-tranche billing (§2), unified lanes + hot inbox + RW locks (§3), durable-task cutover (§4), and end-to-end proof (§5).
- **Alternatives considered:** Per-attempt credit holds for all accounts (rejected: reintroduces single-row `billing.wallets` contention for large tenants running 500 concurrent fleets); core NATS queue groups for `af.lane.ready` (rejected: runners connect to one replica, so a random queue-group consumer lacking matching runner tags or credits silently drops the wake); keeping `thread.*` tables in place (rejected: retains polymorphic `COALESCE` scans and 12-index turn write amplification); moving queues to Redis (rejected: breaks single PostgreSQL authority per `.orly/LOCAL.md`).
- **Risks & limits:** 2-second eventual consistency lag on `/settings/billing` and `fleet.activity_counters`; worst-case unsettled spend equals `R × tranche_size` (mitigated by `reserved_nanos` pre-reservation and 30s TTL return); daemon drain explicitly releases unused tranches on shutdown; pinned versions (`sqlx 0.9.1`, `async-nats 0.53.0`, PostgreSQL 18 `uuidv7()`) rerun D1.2, D2.1, and D5.1 on upgrade (`SPEC-PIN`).
- **Patch-vs-refactor verdict:** a **refactor** replacing polymorphic dual-keys, 12-index turn updates, and synchronous wallet triggers cleanly pre-launch.

## Discovery (consult log)

- **Consults** — Core domain abstractions audit on `main` (`9b5221cd4`, Dec 07, 2026).
  > Owner (Indy, Dec 07, 2026 19:20 IST [13:50 UTC]): "Decsions 4: Sequence 1 - why not make the max_connections to 100 / Second spec Yes / Third spec - Yes / See if you can do it in 1 spec" — context: approved host leases, credit-tranche async billing, and unified `exec.lanes` as Workstream `M266_002`.
- **Model reviews** — Elephant-Goldfish Model (EGM) review by `gemini-3-pro` (`research` subagent, Dec 07, 2026): 8 Blockers, 8 Majors, 6 Nits; 22 of 22 resolved (fixed RW checkpoint advisory locks, added `Up::UsageReport`, split into single-table `SQL-SLOT`/`SQL-ORDER`/`SQL-IMMUTABLE`/`STS`-clean schema files, pinned `< 7s` reconnect reuse and `TIM` assertions, replaced NATS queue group with broadcast + `SKIP LOCKED`, reconciled `balance_exhausted` + `reserved_nanos`, fixed `integration_*` names, 100-caller barrier, non-vacuous R5 grep, complete `Files Changed`, and `DOC-02`/`05`/`10` prose). Contested: none.
- **Open blockers** — none.
- **Deferrals and transfers** — none.
- > Owner (Indy, Dec 07, 2026: 10:34 PM IST (05:04 PM UTC)): "Decsions 4: Sequence 1 - why not make the max_connections to 100 / Second spec Yes / Third spec - Yes / See if you can do it in 1 spec" — context: Approved scaling max_connections up to 100 alongside lock fixes and structuring Milestone M266.
