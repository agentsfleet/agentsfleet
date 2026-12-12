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
| Idle scheduler statements | No polling for waiting turns. `TimerDispatcher` sleeps at most 30 seconds between checks of `thread.timers`. | `afd_gateway/src/scheduler/mod.rs`, `afd_cron/src/timer/dispatcher.rs` |
| Per-replica ceilings | Each replica limits active Server-Sent Events (SSE) streams and simultaneous API requests. It rejects new work above each limit. | [Tuning for performance](./config_reference.md#tuning-for-performance) |
| Workers per runner host | 1 by default, at most 64 | `worker_count` and `MAX_WORKERS` in `af_core/src/limits.rs` |
| Where to look first | API load, Postgres connection waits and locks during run assignment and reporting | [What binds first](#what-binds-first) |

## Why it exists

A thousand viewers on one replica share a single NATS connection.
Each live stream still uses memory and a file descriptor on that replica.
Active fleets also add work for [Postgres](./datastore_scaling.md), even when nobody watches the build.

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

The [scheduler](./datastore_scaling.md#the-hot-inbox-and-ready-lane-queue) uses `idx_lanes_ready_schedule` to find ready lanes without scanning every fleet.
It skips lanes another replica has locked.

Before sending `Down::Run`, the daemon records which worker owns the work.
It updates the lane's `fencing_token` and `active_attempt_id`, then creates an `exec.attempts` row for the host's `active_conn_id`.
The transaction commits before the runner receives the assignment.

The indexes in `afd_db/schema` also cover active attempts, fleet lists and runner lists.
A page of workspace or lane history can draw on both pending turns in `exec.inbox` and finished turns in `exec.messages`.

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

1. **Adding runners to fix slow reporting.** Check API load, database connection waits and row locks first.
2. **Ignoring queue age.** A fixed ordering can leave an eligible fleet waiting indefinitely. [Placement](./runner_fleet.md#placement) accounts for how long work has waited.
3. **Raising `publish_deadline_ms` during an outage.** A longer wait holds up the caller. A [gap signal](./datastore_scaling.md#when-a-signal-is-lost) tells readers to reload from Postgres.
4. **Relying on a sampled backlog.** Count rows in `exec.inbox` for the current number of unsettled turns.

### Runner host loss and add

If a host stops responding, look up `runner.connections.lease_expires_at`.
The host has no direct connection to Postgres or NATS.
When its lease expires, `TimerDispatcher` finds the affected attempts by `active_conn_id`.

The daemon records `billed_at`, clears the old assignment and sets `exec.lanes.ready_at` for lanes with waiting turns.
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
