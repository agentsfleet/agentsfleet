---
type: explanation
audience: contributor
verified: 2026-12-09
product_version: 0.99.0
executable: false
---

# Scaling

## What it is

This page says how to size an `agentsfleet` deployment and which part binds first.
The parts are `agentsfleetd` API replicas, Postgres, the NATS bus, and runner hosts.
[Datastores](./datastore_scaling.md) owns what each store holds; this page owns how big each must be.

| Fact | Value | Source |
|---|---|---|
| Bus connections | One NATS connection per replica, bound by the machine's file descriptors | `afd_bus::nats::connect` |
| Idle scheduler statements | None: every background task (`cron:timers`, `memory:ingest`, `checkpoint_maintenance`, `connector:outbound`) sleeps on NATS wake + exact next-due deadline (0 idle SQL queries/min) | `afd_gateway/src/scheduler/mod.rs`, `afd_cron/src/timer/dispatcher.rs` |
| Per-replica ceilings | Server-Sent Events (SSE) streams and API requests in flight; each refuses past its ceiling | [Tuning for performance](./config_reference.md#tuning-for-performance) |
| Workers per runner host | 1 by default, at most 64 | `worker_count`; `MAX_WORKERS` in `af_core/src/limits.rs` |
| What binds first | API replicas and Postgres writes on the run and report path | [What binds first](#what-binds-first) |

## Why it exists

Sizing by the wrong unit wastes money or drops work.
Fleet count and viewer count add no bus connections, while active fleets do add Postgres work.
This page names the unit for each part.

## How it behaves

### What binds first

The run and report path does the durable writes.
Steady-state active runs issue zero mid-run updates to `loops.runs` or `loops.threads`: one host `Up::Heartbeat` every 15 s updates a single `runner.connections` row, and mid-run `Up::UsageReport` frames append to `billing.usage_events` and debit `billing.wallets` atomically via `billing.usage_events_settle()`.
Settlement prunes the finished row from `loops.inbox`, appends it to `loops.messages`, releases the lane, and records any outbound delivery in one statement (`afd_fleet/src/run/sql/commit_report.sql`).

Both `agentsfleetd` replicas and Postgres scale out, and the hot path is shardable per fleet.
The symptom is a climbing run or report p99, with Postgres connections saturated or rows contended.
The fix is more replicas and a larger Postgres.

Runners add compute, not control-plane throughput.

### Datastore limits

| Limit | Value | Where |
|---|---|---|
| NATS nodes | Two in production, two in development, three locally | [Datastores](./datastore_scaling.md#deployment) |
| Postgres `max_connections` | Production `[database.api] max_connections = 100` (`deploy/fly/agentsfleetd-prod/agentsfleetd.toml`); keep sum across replicas under cluster limit | `deploy/fly/agentsfleetd-prod/agentsfleetd.toml` |
| Postgres pool per replica | `DATABASE_POOL_SIZE`; each deployment sets its own | `afd_db/src/config/sizing.rs` |
| Pooler | PlanetScale's PgBouncer on port 6432 for the API; the migrator stays on 5432 | `playbooks/founding/02_preflight/02_credentials.sh` |
| Region | Production Postgres in `us-east` beside Fly `iad`; development in `aws-us-east-2` | `playbooks/operations/database_region_move/` |

Every replica's pool plus the migrator must fit under `max_connections`.
Past it, Postgres refuses with `53300`, and sqlx retries silently until the acquire timeout.
The daemon reports that as a pool stall and answers `UZ-INTERNAL-001`; it is not an outage.

A checkout pings only a connection idle for at least `PING_AFTER_IDLE`, 1 s (`afd_db/src/pool/mod.rs`).
`agentsfleet_db_pool_checkout_pings_total` counts those pings.

### Connection and stream budgets

Publishers, wake listeners, the outbound worker and every viewer share the replica's one NATS connection.
The hub keeps one native subscription per subject with local readers, so a viewer costs a local receiver.

Each SSE response holds a permit until its body drops, and waiting bodies hold no operating-system thread.
About 300 file descriptors go to requests, Postgres and NATS, so a stock 1,024 limit leaves room for 256 streams.
The daemon neither raises `RLIMIT_NOFILE` nor checks `SSE_MAX_STREAMS` against it.

The in-flight ceiling covers API routes only, through tower's `GlobalConcurrencyLimitLayer` under `LoadShedLayer`.
A shed request gets 429 `UZ-API-001` with `Retry-After: 1`; probe and stream routes sit outside it.

### Hot-table storage and lock isolation

Hot mutable tables (`loops.threads`, `loops.inbox`, `runner.parks`, `fleet.durable_tasks`, `runner.runners`, `billing.wallets`, `billing.usage_daily`, and `fleet.activity_counters`) run with `fillfactor = 70`, and `runner.connections` runs with `fillfactor = 50` so 15-second host-heartbeat heartbeats stay in-place Heap-Only Tuple (HOT) updates without index churn or page splits under 5,000+ concurrent runs.
Host-capacity updates (`afd_runner::capacity` `share_host.sql`) acquire `FOR KEY SHARE` on `runner.runners` so host updates never contend with heartbeat heartbeats, and `billing.wallets` is updated strictly as a leaf lock in `tenant_id` order inside `billing.usage_events_settle()`.
Normal per-lane checkpoint commits take a shared workspace advisory lock plus an exclusive per-lane (or per-repository) advisory lock (`identity.lock_thread_storage`), allowing parallel fleets in one workspace to checkpoint concurrently while workspace key rotation and orphan Garbage Collection (GC) serialize strictly via `identity.lock_workspace_storage`.
`RunCache` partitions misses per run so durable tasks with `reported: None` route to `Answer::PerRun` without evicting sibling chat entries, and `[nats] default_wake_queue_size` defaults to `1,024` (NATS broadcast capacity `4,096`) to absorb 1,000-fleet wake bursts without evictions.

### Assignment cost

Assignment claims ready lanes directly from `loops.threads` via the partial index `idx_threads_ready_schedule` (`WHERE ready_at IS NOT NULL`) joined to `fleet.fleets` for `required_tags`, locking disjoint candidates across replicas with `FOR NO KEY UPDATE SKIP LOCKED` (`afd_fleet/src/run/sql/run/claim_ready_lane.sql`).
An empty ready set returns immediately with no full-fleet scan.
Because broadcast `Subject::LaneReady` wakes every replica with eligible runner capacity and `SKIP LOCKED` distributes rows without rollback, tagged lanes are never dropped by mismatched replicas.

Assignment updates the claimed lane's `fencing_token` and `active_run_id`, opens an `loops.runs` row bound to the host's `active_connection_id`, and commits before pushing `Down::Run`.

An index in `afd_db/schema` serves each recurring read.
The reads are ready lanes, a fleet's active attempt, a workspace's or a lane's turn page across `loops.inbox` and `loops.messages`, the fleet list, and the runner list.

Fleet memory load sorts on purpose: it reads a fleet's whole memory with no `LIMIT`, where a sort beats an ordered index scan.

### Tuning knobs

[Tuning for performance](./config_reference.md#tuning-for-performance) owns every key, its default and the cost of moving it.
Three levers have no key: the `agentsfleetd` replica count, the runner host count, and `worker_count`, which the daemon sends over the runner link.
Raise replicas when run or report p99 climbs or viewers keep hitting the SSE ceiling, and add hosts when more compute is needed.

The bus `publish_deadline_ms` (250) and `connect_timeout_ms` (5000) are compiled defaults in `afd_bus::nats::Tuning`; nothing sets them.

### Workers per host

`worker_count` sets how many concurrent runs (chat and durable tasks) one runner host runs at once.
It is a capacity knob, because workers share the host's CPU, memory, disk and network.

It also widens the failure domain: one host loss interrupts N runs, not one.
At the 64-worker ceiling with the 2-core sandbox default, a host under 128 cores is oversubscribed.

### Sizing procedure

```
Inputs: R replicas, N runner hosts, Z fleets, S peak SSE viewers, P_conn NATS connection limit

1. Bus:      R connections; assert R + reconnect headroom <= P_conn.
             Z and S add no bus connections.
2. Idle:     0 scheduler statements per second.
             Measure the candidate query at fleet count Z.
3. Hot path: peak turns per second -> size R and Postgres so run and report p99 hold.
4. Streams:  S / R <= SSE_MAX_STREAMS, with descriptors and memory to match.
5. Runners:  N hosts x worker_count >= peak concurrent runs.
```

### Anti-patterns

1. **Adding runners to fix run or report latency.** Scale replicas and Postgres.
2. **Ordering candidates by a fixed key that ignores queue age.** Such an order can starve eligible fleets; [placement](./runner_fleet.md#placement) ages each head.
3. **Raising `publish_deadline_ms` to ride out an outage.** The gap marker recovers the frame; a longer wait buys nothing.
4. **Reading the backlog from a gauge.** Count rows in `loops.inbox` in Postgres.

### Runner host loss and add

A dead host leaks no datastore or bus connection.
Its host heartbeat lapses at `runner.connections.heartbeat_expires_at`, `TimerDispatcher` bulk-reaps its `loops.runs` on `active_connection_id`, stamps `billed_at`, sets `ready_at` on the affected `loops.threads`, and broadcasts wakes so another runner re-issues each turn under a higher fence.
[Runner fleet](./runner_fleet.md#failure-recovery-model) owns the departure timers and the recovery path.

A new host opens its connection and advertises capacity, and existing runs keep their owners.

## Limits

- No measurement exists. The rig baselines went with the `afd_bench` lane, and only `bench-http` and `bench-recovery` remain.
- Discovery work grows with eligible active fleets; no partitioned scheduler exists.
- Multi-region deployment is unsized.

## Related

- [Datastores](./datastore_scaling.md): where each fact lives and what a lost signal costs.
- [Configuration reference](./config_reference.md): every knob's key and default.
- [Data flow](./data_flow.md): the live tail and the connection topology.
- [Runner fleet](./runner_fleet.md): enrolment, capacity and recovery.
- [Observability](./observability.md): the metrics named here.
