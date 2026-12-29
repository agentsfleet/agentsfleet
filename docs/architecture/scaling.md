---
type: explanation
audience: contributor
verified: 2026-12-29
executable: false
---

# Scaling

If a run waits while runners look idle, check [which hosts qualify](#assignment-cost) before adding capacity.
If a completed run takes too long to appear in chat, check [API and database load](#what-binds-first).

## What it is

| Fact | Value | Source |
|---|---|---|
| Bus connections | One NATS connection per replica, bound by the machine's file descriptors | `afd_bus::nats::connect` |
| Idle scheduler | Workers wait for a notification or the next deadline. They have no fixed database polling interval. | `afd_gateway/src/scheduler/mod.rs`, `afd_cron/src/timer/dispatcher.rs` |
| Per-replica ceilings | Server-Sent Events (SSE) streams and API requests in flight; each refuses past its ceiling | [Tuning for performance](./config_reference.md#tuning-for-performance) |
| Workers per runner host | 1 by default, as many as the host's memory and disk admit | `worker_count`; `DEFAULT_WORKERS` in `af_core/src/limits.rs` |
| What binds first | API replicas and Postgres writes on the run and report path | [What binds first](#what-binds-first) |

## Why it exists

All viewers on one replica share a single NATS connection.
Each stream uses memory on the replica. Each client connection also needs a file descriptor.

Active fleets also add work for [Postgres](./datastore_scaling.md), even when nobody has the conversation open.

## How it behaves

### What binds first

Check assignment latency and the time to save a report separately.
By default, a host sends one heartbeat every 15 seconds for all its runs.
That heartbeat updates `runner.connections`, leaving the run and thread rows untouched.

A usage report appends [charges](./billing.md#how-a-run-is-charged) while the run continues.
The [final report](../../rustd/crates/daemon/afd_fleet/src/run/sql/commit_report.sql) moves the completed turn from `loops.active_turns` to `loops.done_turns`.
The same statement releases the lane and records any outbound reply.

### Datastore limits

| Limit | Value | Where |
|---|---|---|
| NATS nodes | Two in production, two in development, three locally | [Datastores](./datastore_scaling.md#deployment) |
| API pool per replica | Both deployments set `[database.api] max_connections` ([value](./config_reference.md#database-and-bus)). The role setting overrides `DATABASE_POOL_SIZE`. | `deploy/fly/agentsfleetd-prod/agentsfleetd.toml`, [configuration precedence](./config_reference.md#precedence) |
| Postgres server | Check the server's `max_connections` before adding replicas. Leave room for migrations, monitoring and other clients. | `afd_db/src/config/sizing.rs` |
| Pooler | The API connects through PlanetScale's PgBouncer on port 6432. Migrations use port 5432. | `playbooks/founding/02_preflight/02_credentials.sh` |
| Region | Production Postgres runs in `us-east` near Fly `iad`. Development uses `aws-us-east-2`. | `playbooks/founding/03_priming_infra/001_playbook.md` |

Add up the API pool limits across replicas.
If the total already reaches the database limit, another replica can increase connection waits.

Postgres returns `53300` when it runs out of connections.
SQLx retries until the deadline for obtaining a connection.
If the wait expires, the daemon reports a pool stall and returns `UZ-INTERNAL-001`.

The pool hands out idle connections without a pre-acquire ping (`test_before_acquire(false)` in `afd_db/src/pool/open.rs`).
If Postgres closes an idle backend, the first statement fails with a connection-lost error and SQLx discards that connection.
The next checkout opens a fresh one, while explicit readiness probes still call `Db::ping()`.

### Connection and stream budgets

Publishers, listeners, the outbound worker and viewers share one NATS connection per replica.
For each subject, the first local reader opens a subscription.
Additional viewers receive updates through the same subscription.

Each open stream holds a Server-Sent Events (SSE) permit until the response ends.
Waiting for an update leaves the operating system thread free to handle other work.

The default stream limit is 256 per replica. Budget file descriptors for HTTP connections, Postgres and NATS as well.

Check `RLIMIT_NOFILE` when raising `SSE_MAX_STREAMS`.
The daemon leaves the operating system limit unchanged and never compares the two settings.

API requests have a separate limit enforced by Tower's `GlobalConcurrencyLimitLayer` under `LoadShedLayer`.
At capacity, the API returns HTTP 429 with `UZ-API-001` and `Retry-After: 1`.
Health checks and streaming routes sit outside that limit.

### Hot-table storage and lock isolation

Postgres reserves space on frequently updated pages so the next row version can fit on the same page.

| Tables | `fillfactor` |
|---|---|
| `runner.connections` | 50 |
| `loops.threads`, `loops.active_turns`, `loops.timers`, `runner.parks`, `runner.checkpoint_heads`, `fleet.tasks`, `runner.runners`, `billing.wallets`, `billing.usage_daily`, `fleet.activity_counters` | 70 |
| `loops.runs`, `loops.subagent_roles` | 80 |

The active connection index excludes `heartbeat_expires_at` so heartbeats can use heap-only tuple updates.
[Renewals](../../rustd/crates/daemon/afd_runner/src/capacity/mod.rs) take `FOR KEY SHARE` on `runner.runners`.
[Starting a new run](../../rustd/crates/daemon/afd_fleet/src/run/issue/sql/lock_issue_scope_and_host.sql) takes `FOR UPDATE` on the same row.

[Billing](./billing.md#direct-atomic-settlement-and-deadlock-safety) locks wallets last, in account order.

Checkpoint writes take a shared workspace lock and an exclusive lock on the lane or repository (`identity.lock_thread_storage`).
Independent lanes can commit together.
Key rotation and orphan cleanup need the exclusive workspace lock (`identity.lock_workspace_storage`).

`RunCache` keeps separate entries for each run, so a task with `reported: None` can use `Answer::PerRun` without evicting chat entries.
The [wake queue](./config_reference.md#database-and-bus) holds 1,024 fleets by default.
If the queue drops a notification, the work stays in Postgres.

### Assignment cost

A ready lane is a thread with `ready_at IS NOT NULL`.
The [assignment query](../../rustd/crates/daemon/afd_fleet/src/run/sql/run/claim_ready_lane.sql) uses `idx_threads_ready_schedule` to find candidates.
Each replica skips rows that another replica has locked (`FOR NO KEY UPDATE SKIP LOCKED`).

If a runner has capacity but takes no work, check the fleet's `required_tags` against the host labels.
An account-owned host can take only that account’s fleets using its own model key.
Also check whether a healthy host still holds the parked sandbox or a task needs a decision model.

The daemon increments `fencing_token`, sets `active_run_id` and records the host connection in `loops.runs`.
Only after the transaction commits does it send `Down::Run`.

The [schema files](../../rustd/crates/daemon/afd_db/schema/) define the indexes for ready lanes, active attempts, turns, fleets and runners.
A workspace or lane history page can span both `loops.active_turns` and `loops.done_turns`.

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
3. Measure the 99th percentile of assignment and report latency at peak load. Check the database connection budget before adding replicas.
4. Compare peak streams on each replica with `SSE_MAX_STREAMS`. Allow enough file descriptors and memory for those streams.
5. Compare peak concurrent runs with the total `worker_count` on [eligible hosts](#assignment-cost).

### Anti-patterns

- Adding runners cannot resolve a full API connection pool. Check pool waits and Postgres capacity first.
- A fixed ordering can starve eligible fleets. Keep queue age in the [placement rules](./runner_fleet.md#placement).
- A longer `publish_deadline_ms` can delay [recovery after a lost signal](./datastore_scaling.md#when-a-signal-is-lost).
- A gauge can lag behind the queue. Count rows in `loops.active_turns` for the current backlog.

### Runner host loss and add

When `runner.connections.heartbeat_expires_at` passes, the daemon closes outstanding runs for that connection and records `billed_at`.

`TimerDispatcher` sets `ready_at` on affected `loops.threads` with waiting turns and broadcasts wakes so another runner takes over under a higher fence.
That higher fencing token lets the daemon reject late updates from the old runner.

A new host announces free capacity when it connects.
Runs already in progress stay on their current hosts.
See [runner recovery](./runner_fleet.md#failure-recovery-model) for the timing.

## Limits

- The deployment has no current capacity measurements. Use `bench-http` and `bench-recovery` to collect fresh baselines.
- Finding eligible work takes more effort as more fleets become active. The scheduler has no partitions.
- We have no sizing estimates for a deployment across several regions.

## Related
- [Where data lives and how to recover missed signals](./datastore_scaling.md)
- [Configuration keys and defaults](./config_reference.md)
- [Live updates and connections](./data_flow.md)
- [Runner enrolment, capacity and recovery](./runner_fleet.md)
- [Metrics](./observability.md)
