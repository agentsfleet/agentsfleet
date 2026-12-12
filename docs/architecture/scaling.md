---
type: explanation
audience: contributor
verified: 2026-12-09
product_version: 0.99.0
executable: false
---

# Scaling

## What it is

A build waits for a worker even though several runners look idle.
Check [which hosts can take that build](#assignment-cost) before adding another runner.
If the build finished but its result arrived late, start with [API and database load](#what-binds-first).

| Fact | Value | Source |
|---|---|---|
| Bus connections | One NATS connection per replica, bound by the machine's file descriptors | `afd_bus::nats::connect` |
| Idle scheduler statements | None: every background task (`cron:timers`, `memory:ingest`, `checkpoint_maintenance`, `connector:outbound`) sleeps on NATS wake + exact next-due deadline (0 idle SQL queries/min) | `afd_gateway/src/scheduler/mod.rs`, `afd_cron/src/timer/dispatcher.rs` |
| Per-replica ceilings | Server-Sent Events (SSE) streams and API requests in flight; each refuses past its ceiling | [Tuning for performance](./config_reference.md#tuning-for-performance) |
| Workers per runner host | 1 by default, at most 64 | `worker_count`; `MAX_WORKERS` in `af_core/src/limits.rs` |
| What binds first | API replicas and Postgres writes on the run and report path | [What binds first](#what-binds-first) |

## Why it exists

A thousand viewers on one replica share a single NATS connection.
Each live stream still uses memory and a file descriptor on that replica.
Active fleets also add work for [Postgres](./datastore_scaling.md), even when nobody watches the build.

## How it behaves

### What binds first

The run and report path does the durable writes.
Steady-state active runs issue zero mid-run updates to `loops.runs` or `loops.threads`: one host `Up::Heartbeat` every 15 s updates a single `runner.connections` row, and mid-run `Up::UsageReport` frames append to `billing.usage_events` and debit `billing.wallets` atomically via `billing.usage_events_settle()`.
Settlement prunes the finished row from `loops.inbox`, appends it to `loops.messages`, releases the lane, and records any outbound delivery in one statement (`afd_fleet/src/run/sql/commit_report.sql`).

By default, each host sends `Up::LeaseHeartbeat` every 15 seconds.
One heartbeat updates a single `runner.connections` row for all active runs on that host.
Each `Up::UsageReport` adds usage events that the [billing worker](./billing.md#how-a-run-is-charged) settles in batches.

At completion, the daemon moves the turn from `loops.inbox` to `loops.messages`.
The same statement releases the lane and records any outbound delivery (`afd_fleet/src/run/sql/commit_report.sql`).

### Datastore limits

| Limit | Value | Where |
|---|---|---|
| NATS nodes | Two in production, two in development, three locally | [Datastores](./datastore_scaling.md#deployment) |
| API pool per replica | Production sets `[database.api] max_connections = 100`. The role setting overrides `DATABASE_POOL_SIZE`. | `deploy/fly/agentsfleetd-prod/agentsfleetd.toml`, [configuration precedence](./config_reference.md#precedence) |
| Postgres server | Check the server's `max_connections` before adding replicas. Leave room for migrations, monitoring and other clients. | `afd_db/src/config/sizing.rs` |
| Pooler | The API connects through PlanetScale's PgBouncer on port 6432. Migrations use port 5432. | `playbooks/founding/02_preflight/02_credentials.sh` |
| Region | Production Postgres runs in `us-east` near Fly `iad`. Development uses `aws-us-east-2`. | `playbooks/operations/database_region_move/` |

Add up the API pool limits across replicas.
If the total already reaches the database limit, another replica can increase connection waits.

Postgres returns `53300` when it runs out of connections.
SQLx retries until the deadline for obtaining a connection.
If the wait expires, the daemon reports a pool stall and returns `UZ-INTERNAL-001`.

By default, the pool tests a connection before reuse if it has been idle for at least one second.
See `PING_AFTER_IDLE` in `afd_db/src/pool/mod.rs`.
The metric `agentsfleet_db_pool_checkout_pings_total` counts those tests.

### Connection and stream budgets

Publishers, listeners, the outbound worker and viewers share one NATS connection per replica.
For each subject, the first local reader opens a subscription.
Additional viewers receive updates through the same subscription.

Each open stream holds a Server-Sent Events (SSE) permit until the response ends.
Waiting for an update leaves the operating system thread free to handle other work.

With a limit of 1,024 file descriptors, a replica using about 300 for requests, Postgres and NATS has room for 256 streams.
Check `RLIMIT_NOFILE` when raising `SSE_MAX_STREAMS`.
The daemon leaves the operating system limit unchanged and never compares the two settings.

API requests have a separate limit enforced by Tower's `GlobalConcurrencyLimitLayer` under `LoadShedLayer`.
At capacity, the API returns HTTP 429 with `UZ-API-001` and `Retry-After: 1`.
Health checks and streaming routes sit outside that limit.

### Hot-table storage and lock isolation

Hot mutable tables (`loops.threads`, `loops.inbox`, `runner.parks`, `fleet.tasks`, `runner.runners`, `billing.wallets`, `billing.usage_daily`, and `fleet.activity_counters`) run with `fillfactor = 70`, and `runner.connections` runs with `fillfactor = 50` so 15-second host heartbeats stay in-place Heap-Only Tuple (HOT) updates without index churn or page splits under 5,000+ concurrent runs.
Host-capacity updates (`afd_runner::capacity` `share_host.sql`) acquire `FOR KEY SHARE` on `runner.runners` so host updates never contend with host heartbeats, and `billing.wallets` is updated strictly as a leaf lock in `tenant_id` order inside `billing.usage_events_settle()`.
Normal per-lane checkpoint commits take a shared workspace advisory lock plus an exclusive per-lane (or per-repository) advisory lock (`identity.lock_thread_storage`), allowing parallel fleets in one workspace to checkpoint concurrently while workspace key rotation and orphan Garbage Collection (GC) serialize strictly via `identity.lock_workspace_storage`.
`RunCache` partitions misses per run so durable tasks with `reported: None` route to `Answer::PerRun` without evicting sibling chat entries, and `[nats] default_wake_queue_size` defaults to `1,024` (NATS broadcast capacity `4,096`) to absorb 1,000-fleet wake bursts without evictions.

### Assignment cost

Assignment claims ready lanes directly from `loops.threads` via the partial index `idx_threads_ready_schedule` (`WHERE ready_at IS NOT NULL`) joined to `fleet.fleets` for `required_tags`, locking disjoint candidates across replicas with `FOR NO KEY UPDATE SKIP LOCKED` (`afd_fleet/src/run/sql/run/claim_ready_lane.sql`).
An empty ready set returns immediately with no full-fleet scan.
Because broadcast `Subject::LaneReady` wakes every replica with eligible runner capacity and `SKIP LOCKED` distributes rows without rollback, tagged lanes are never dropped by mismatched replicas.

Assignment updates the claimed lane's `fencing_token` and `active_run_id`, opens an `loops.runs` row bound to the host's `active_connection_id`, and commits before pushing `Down::Run`.

An index in `afd_db/schema` serves each recurring read.
The reads are ready lanes, a fleet's active attempt, a workspace's or a lane's turn page across `loops.inbox` and `loops.messages`, the fleet list, and the runner list.

The indexes in `afd_db/schema` also cover active attempts, fleet lists and runner lists.
A page of workspace or lane history can draw on both pending turns in `loops.inbox` and finished turns in `loops.messages`.

The full fleet memory query has no `LIMIT`.
For that query, sorting all the results can cost less than scanning an index in order.

### Tuning knobs

[Tuning for performance](./config_reference.md#tuning-for-performance) lists the settings, their defaults and the cost of changing them.
Change the number of API replicas or runner hosts in the deployment.
The daemon sends `worker_count` to each runner when it connects.

If viewers hit the stream limit, compare the load across replicas.
Check the busiest replica against `[server] max_sse_streams` before increasing capacity.

The bus uses the compiled defaults in `afd_bus::nats::Tuning`.
It allows 250 milliseconds for a send (`publish_deadline_ms`) and 5,000 milliseconds for a connection (`connect_timeout_ms`).

### Workers per host

`worker_count` limits the number of chat runs and durable tasks that one host can run at once.
Those workers share the host's processors, memory, disk and network.

Losing a host interrupts every run on it.
At the default of two cores per sandbox, 64 busy workers share processors on any host with fewer than 128 cores.

### Sizing procedure

1. Allow one NATS connection per replica and leave room for reconnects.
2. Measure the query that selects ready lanes at the expected fleet count.
3. Measure assignment and report p99 at peak turns per second. Check the database connection budget before adding replicas.
4. Compare peak streams on each replica with `SSE_MAX_STREAMS`. Allow enough file descriptors and memory for those streams.
5. Compare peak concurrent runs with the total `worker_count` on [eligible hosts](#assignment-cost).

### Anti-patterns

1. **Adding runners to fix run or report latency.** Scale replicas and Postgres.
2. **Ordering candidates by a fixed key that ignores queue age.** Such an order can starve eligible fleets; [placement](./runner_fleet.md#placement) ages each head.
3. **Raising `publish_deadline_ms` to ride out an outage.** The gap marker recovers the frame; a longer wait buys nothing.
4. **Reading the backlog from a gauge.** Count rows in `loops.inbox` in Postgres.

### Runner host loss and add

A dead host leaks no datastore or bus connection.
Its host heartbeat lapses at `runner.connections.heartbeat_expires_at`, `TimerDispatcher` bulk-reaps its `loops.runs` on `active_connection_id`, stamps `billed_at`, sets `ready_at` on the affected `loops.threads`, and broadcasts wakes so another runner re-issues each turn under a higher fence.
[Runner fleet](./runner_fleet.md#failure-recovery-model) owns the departure timers and the recovery path.

The daemon records `billed_at`, clears the old assignment and sets `loops.threads.ready_at` for lanes with waiting turns.
It wakes the scheduler so another runner can take eligible work with a higher fencing token.
That token lets the daemon reject late updates from the old runner.

A new host announces free capacity when it connects.
Runs already in progress stay on their current hosts.
See [runner recovery](./runner_fleet.md#failure-recovery-model) for the timing.

## Limits

- The deployment has no current capacity measurements. The old `afd_bench` baselines are gone. Only `bench-http` and `bench-recovery` remain.
- Finding eligible work takes more effort as more fleets become active. The scheduler has no partitions.
- We have no sizing estimates for a deployment across several regions.

## Related
- [Where data lives and how to recover missed signals](./datastore_scaling.md)
- [Configuration keys and defaults](./config_reference.md)
- [Live updates and connections](./data_flow.md)
- [Runner enrolment, capacity and recovery](./runner_fleet.md)
- [Metrics](./observability.md)
