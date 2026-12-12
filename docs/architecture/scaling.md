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
| Idle scheduler statements | No polling for waiting turns. `TimerDispatcher` sleeps at most 30 seconds between checks of `thread.timers`. | `afd_gateway/src/scheduler/mod.rs`, `afd_cron/src/timer/dispatcher.rs` |
| Per-replica ceilings | Server-Sent Events (SSE) streams and API requests in flight; each refuses past its ceiling | [Tuning for performance](./config_reference.md#tuning-for-performance) |
| Workers per runner host | 1 by default, at most 64 | `worker_count`; `MAX_WORKERS` in `af_core/src/limits.rs` |
| Where to look first | API load, Postgres connection waits and locks during run assignment and reporting | [What binds first](#what-binds-first) |

## Why it exists

Sizing by the wrong unit wastes money or drops work.
Fleet count and viewer count add no bus connections, while active fleets do add Postgres work.
This page names the unit for each part.

## How it behaves

### What binds first

When the 99th percentile (p99) for run assignment or reporting rises, check how long requests wait for Postgres connections and row locks.
Before adding API replicas, check the [connection budget](#datastore-limits).
If builds wait to start, check whether [eligible runners](#assignment-cost) have idle workers.

By default, each host sends `Up::LeaseHeartbeat` every 15 seconds.
One heartbeat updates a single `runner.connections` row for all active runs on that host.
Each `Up::UsageReport` adds usage events that the [billing worker](./billing.md#how-a-run-is-charged) settles in batches.

At completion, the daemon moves the turn from `exec.inbox` to `exec.messages`.
The same statement releases the lane and records any outbound delivery (`afd_fleet/src/run/sql/commit_report.sql`).

### Datastore limits

| Limit | Value | Where |
|---|---|---|
| NATS nodes | Two in production, two in development, three locally | [Datastores](./datastore_scaling.md#deployment) |
| API pool per replica | Production sets `[database.api] max_connections = 100`. The role setting overrides `DATABASE_POOL_SIZE`. | `deploy/fly/agentsfleetd-prod/agentsfleetd.toml`, [configuration precedence](./config_reference.md#precedence) |
| Postgres server | Check the server's `max_connections` before adding replicas. Leave room for migrations, monitoring and other clients. | `afd_db/src/config/sizing.rs` |
| Pooler | PlanetScale's PgBouncer on port 6432 for the API; the migrator stays on 5432 | `playbooks/founding/02_preflight/02_credentials.sh` |
| Region | Production Postgres in `us-east` beside Fly `iad`; development in `aws-us-east-2` | `playbooks/operations/database_region_move/` |

Add up the API pool limits across replicas.
If the total already reaches the database limit, another replica can increase connection waits.

Postgres returns `53300` when it runs out of connections.
SQLx retries until the pool's acquisition timeout.
The daemon reports a pool stall and returns `UZ-INTERNAL-001` if the wait expires.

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

Postgres uses `fillfactor` to set the percentage of each page that inserts can fill.
The remaining space lets rows grow during updates.

| Fill factor | Tables |
|---|---|
| 50% | `runner.connections` for host heartbeats |
| 70% | `exec.lanes`, `exec.inbox`, `runner.parks`, `fleet.durable_tasks`, `runner.runners`, `billing.wallets`, `billing.usage_daily`, `fleet.activity_counters` |

Host capacity checks take a `FOR KEY SHARE` lock on `runner.runners` (`afd_runner/src/capacity/sql/share_host.sql`).
Credit reservations and [billing settlement](./billing.md#how-a-run-is-charged) lock the account's wallet.

Fleets can save checkpoints at the same time in one workspace.
`identity.lock_lane_storage` takes a shared workspace lock and an exclusive lock for one lane or repository.
Key rotation and cleanup of orphaned objects use `identity.lock_workspace_storage` to wait for all active saves to finish.

`RunCache` tracks each run separately.
At capacity, it drops expired entries before refusing a new run.

The [wake queue](./config_reference.md#nats) holds 1,024 fleets by default, and the NATS subscription capacity defaults to 4,096 messages.

### Assignment cost

An idle worker can take a build only if its host matches the fleet's `required_tags`.
A durable task also needs a host that supports durable tasks.
Check the other eligibility rules in `afd_fleet/src/run/sql/run/claim_ready_lane.sql`.

The [scheduler](./datastore_scaling.md#the-hot-inbox-and-ready-lane-queue) looks up ready lanes in `idx_lanes_ready_schedule` and skips lanes another replica has locked.
The index lets the scheduler find an empty queue without scanning every fleet.

Assignment updates the lane's `fencing_token` and `active_attempt_id`.
It opens an `exec.attempts` row tied to the host's `active_conn_id` and commits before sending `Down::Run`.

An index in `afd_db/schema` serves each recurring read.
The reads are ready lanes, a fleet's active attempt, a workspace's or a lane's turn page across `exec.inbox` and `exec.messages`, the fleet list, and the runner list.

Fleet memory load sorts on purpose: it reads a fleet's whole memory with no `LIMIT`, where a sort beats an ordered index scan.

### Tuning knobs

[Tuning for performance](./config_reference.md#tuning-for-performance) owns every key, its default and the cost of moving it.
Three levers have no key: the `agentsfleetd` replica count, the runner host count, and `worker_count`, which the daemon sends over the runner link.

If viewers hit the stream limit, compare the load across replicas.
Check the busiest replica against `[server] max_sse_streams` before increasing capacity.

The bus `publish_deadline_ms` (250) and `connect_timeout_ms` (5000) are compiled defaults in `afd_bus::nats::Tuning`; nothing sets them.

### Workers per host

`worker_count` sets how many concurrent runs (chat and durable tasks) one runner host runs at once.
It is a capacity knob, because workers share the host's CPU, memory, disk and network.

Losing a host interrupts every run on it.
At the default of two cores per sandbox, 64 busy workers share processors on any host with fewer than 128 cores.

### Sizing procedure

1. Allow one NATS connection per replica and leave room for reconnects.
2. Measure the query that selects ready lanes at the expected fleet count.
3. Measure assignment and report p99 at peak turns per second. Check the database connection budget before adding replicas.
4. Compare peak streams on each replica with `SSE_MAX_STREAMS`. Allow enough file descriptors and memory for those streams.
5. Compare peak concurrent runs with the total `worker_count` on [eligible hosts](#assignment-cost).

### Anti-patterns

1. **Adding runners to fix slow reporting.** Check API load, database connection waits and row locks first.
2. **Ordering candidates by a fixed key that ignores queue age.** Such an order can starve eligible fleets; [placement](./runner_fleet.md#placement) ages each head.
3. **Raising `publish_deadline_ms` to ride out an outage.** The gap marker recovers the frame; a longer wait buys nothing.
4. **Reading the backlog from a gauge.** Count rows in `exec.inbox` in Postgres.

### Runner host loss and add

A dead host leaks no datastore or bus connection.
Its host lease lapses at `runner.connections.lease_expires_at`, `TimerDispatcher` bulk-reaps its `exec.attempts` on `active_conn_id`, stamps `billed_at`, sets `ready_at` on the affected `exec.lanes`, and broadcasts wakes so another runner re-issues each turn under a higher fence.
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
