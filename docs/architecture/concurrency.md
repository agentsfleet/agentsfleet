---
type: explanation
audience: contributor
verified: 2026-12-29
executable: false
---

# Concurrency

## What it is

If shutdown stalls, find the waiting [daemon task](#daemon-tasks) or [runner task](#runner-tasks).
Check who owns it, what can wake it and which shared resources it still holds.

Both `agentsfleetd` and `agentsfleet-runner` use Tokio, Rust's asynchronous runtime.
[Data flow](./data_flow.md) traces messages through channels and the NATS message bus.

## Why it exists

Closing the database pool while a worker still needs it can interrupt shutdown.
Two workers that lock the same rows in opposite orders can each end up waiting for the other.
Before adding a task, identify its owner, its stop signal and its [lock order](#row-lock-and-advisory-lock-order).

## How it behaves

### The five rules

1. **C1. Use one sender and one receiver.** The receiver owns the channel, and broadcasts report missed messages to slow readers.
2. **C2. Stop, join, then release.** Ask the task to stop and wait for it to finish before freeing shared state.
3. **C3. Release locks before blocking.** Never write to a socket while holding a lock the reader needs.
4. **C4. Use one lock per group of shared values.** Document what the lock protects and when to acquire it.
5. **C5. Keep local state private.** If only one task uses the data, an exclusive borrow is enough.

Rust checks ownership transfers, borrowed values' lifetimes and exclusive access.
Reviewers still need to check that shutdown joins spawned tasks, that locks follow the documented order and that blocked operations release them.

Both binaries use `CancellationToken` to request a stop.
`tokio::select!` lets a task respond to cancellation while waiting for a read or write.
`tokio::time::timeout` limits how long a call may take.

Use `broadcast` when every reader needs the message and `mpsc` for commands to a single receiver.
The runner uses `watch` for the latest heartbeat assignment and `JoinSet` to track workers.

Use `tokio::sync::Mutex` if the task must hold the lock across an `await`.
Use `std::sync::Mutex` for a short map update that completes before the task waits.

### Daemon tasks

`Supervisor::spawn` in the daemon binary gives each process-lifetime task a cancellation token and keeps its handle.
`test_boot_to_ready_on_compose` compares a booted daemon's task inventory against `BACKGROUND_TASKS` (`daemon/main/src/inventory.rs`).

Idle workers wait for a connection, a message, a deadline or cancellation.
The table includes both supervised tasks and work that individual requests own.

| Task | Spawned by | Shared state and its guard | Stop path |
|---|---|---|---|
| `accept_loop` | `serve::listen` | Each connection gets a clone of the router. The task owns the listener. | `select!` lets cancellation interrupt `accept()` so the supervisor can join the task. |
| One connection per socket | The accept loop | Its own request stream | The same token |
| SSE response body | An HTTP handler | A stream permit and hub receivers, owned by the body | Dropping the body releases both |
| `app:outbound` | `outbound::spawn` | Lane heads of `loops.done_app_turns`, under a per-lane advisory lock, `SKIP LOCKED` and the holder's token | `select!` on the token, a ping and a finished lane; lanes drain, then joined |
| `app:webhook_refresh` | `serve::start_workers`, after `app:outbound` | Renews each Jira dynamic webhook when it is 15 days old, claiming its row in `app.connections` (`FOR UPDATE SKIP LOCKED`) | `select!` on the token and the exact next-due deadline, then joined |
| `app_webhook_drain` | `serve::start_workers` | Bounded in-flight webhook dispatch queue during graceful shutdown | Drains in-flight webhook handlers on cancellation, then joined |
| `cron:timers` | `timers::spawn`, after `app:outbound` | Due rows of `loops.timers` (`FOR UPDATE SKIP LOCKED`) and `af.timers.wake` hints; runs one-shot wakes, crons, on-demand heartbeat reaps, and approval sweeps | `select!` on the token, exact `MIN(fire_at)` sleep (indefinite when empty), and wake/gap hints, then joined |
| NATS hub pump, one per subject with readers | `Bus::subscribe`, for the first local reader | The subject's one native subscription | The last reader's drop aborts it; `Bus::shutdown` joins every pump |
| NATS gap watcher | `afd_bus::nats::connect` | Client events and the publish debt, under a short mutex | `Bus::shutdown` joins it before the client drains |
| `checkpoint_maintenance` | `serve::start_workers`, after `cron:timers` | Wakes on `af.checkpoint.maintenance.wake` or exact next-due deadline (indefinite when empty); acquires `storage.session()` lazily only after claiming non-empty purges; takes exclusive `identity.lock_workspace_storage` for orphan Garbage Collection (GC) | `select!` on the token; a pass in flight is dropped and its transaction rolls back |
| `memory:ingest` | `serve::start_workers`, after `checkpoint_maintenance` | Claims queued settled turns from `memory.ingest_jobs` (`FOR UPDATE SKIP LOCKED`) on `af.memory.ingest.wake` + local `Notify` + exact `MIN(next_due)` (indefinite when empty), extracting facts into `memory.entries` using Postgres hybrid search (`pgvector` + full-text) | `select!` on the token, NATS wake/gap, local notify, and exact next-due deadline; stops between jobs and joins |
| `bus_shutdown` | The supervisor | The NATS adapter | Calls `Bus::shutdown` on cancellation |
| Runner wake listener | `Wake::listen`, from the gateway scheduler | Broadcast `Subject::LaneReady` (`af.lane.ready`) subscription and bounded wake queue (`wake_queue_capacity_fleets`, 1,024) | The stop token, or a closed subscription, after which the scheduler resubscribes |
| `runner_stream_scheduler` | `serve::runner_stream::spawn` | The connection registry and the API's Postgres pool | The supervisor cancels a child token and joins the scheduler. |
| `runner_stream_listener` | `serve::runner_stream::spawn` | The runner listener and one gateway connection per runner | Stops accepting, then joined |
| `otlp_export` | `serve::open_telemetry`, only when an OpenTelemetry Protocol (OTLP) endpoint is set | The telemetry providers' batch queues | Force-flushes every provider, then joined |
| `analytics_flush` | `serve::open`, last | The product-analytics client's queue | Flushes on cancellation |

If a task belongs to a request, keep a handle that lets the request cancel it.
Set a deadline for completion.

### Runner tasks

`afr_supervisor::run` starts the connection, heartbeat policy and worker pool.
The [runner crates](./runner_execution.md#crates) communicate with the daemon and have no direct dependency on datastore crates.

| Task | Spawned by | Shared state and its guard | Stop path |
|---|---|---|---|
| Native connection | `afr_supervisor::run` | Four streams carry requests and matching replies. Channels and permits limit work in flight. | The connection stays open until workers finish accepted work. The supervisor then joins the task. |
| Heartbeat policy | `afr_supervisor::run` | The current assignment, in a `watch` channel | Halt, then joined |
| Workers | `worker_pool::serve`, one `JoinSet` | Each worker owns its run and sandbox (C5). One coordinator tracks busy lanes. | The [shutdown timer](runner_protocol.md#results-and-acknowledgements) limits time for accepted work and cleanup. The supervisor aborts and joins workers that exceed it. |
| Park keeper | `Parks::start` | Parked sandboxes kept for a fleet's next run, owned by the task | `parks.shutdown()` after the join destroys every park |
| Warm-slot keeper | `afr_engine`'s `WarmSlots::start` on a Firecracker runner | The task boots microVMs ahead of time. A run claims one through a channel. | `WarmSlots::shutdown` stops starting new machines, waits for current starts and destroys unclaimed machines. |
| Guest agent link, one per sandbox | `afr_guest_client` over a socket pair or vsock | The guest agent has at most eight calls at once; the rest wait their turn. The client reconnects when a call finds the sandbox's guest agent connection closed. | Ends with its sandbox |

Workers keep unacknowledged reports in memory. If the runner process exits first, it can lose those reports.
See [results and acknowledgements](runner_protocol.md#results-and-acknowledgements) for retries.

### Channels

| Channel | Kind | Producer to consumer | Payload |
|---|---|---|---|
| Client events | `async-nats` event callback | The NATS client to the gap watcher | The callback sets a flag for each cause and wakes the watcher. A burst of events produces one gap per cause. |
| Subject fan-out | `broadcast`, 4,096 messages by default (`Tuning::channel_capacity`) | A subject's pump to every local reader | Each reader gets the same `Arc<Message>`. If a reader falls behind the buffer, the channel reports how many messages it missed. |
| Cancellation | `CancellationToken` | The supervisor to every task and connection | Tasks can wait for cancellation alongside a blocked read. |
| NATS subjects | Core NATS, at most once | Daemon publishers to each process's hub | A message can go missing. [Datastores](./datastore_scaling.md#when-a-signal-is-lost) explains how subscribers recover. |

Postgres keeps the [turn and delivery queues](./thread_model.md), so they survive a process restart.
Each daemon shares one NATS connection across all publishers and viewers.
The first local reader for a subject opens a subscription, and later readers share it.

Two tests in `afd_bus/src/nats/hub/mod.rs` cover sharing.
`readers_share_one_channel_and_one_payload` checks the message, and `concurrent_openers_make_exactly_one_pump` checks simultaneous subscriptions.

### Locks

Look beside a lock's declaration for the state it protects and the order to take it in (C4).
The hub illustrates why a network call must release the reader's lock first (C3).

The first reader releases the map lock before asking NATS to subscribe.
Other readers wait for `subscribed`, which signals that the client has queued the subscription.
If the first request fails, all readers waiting for it receive the failure.

### Deadlines

Check the call site for the network deadline.
Each call uses `tokio::time::timeout` or the client's timeout.
Postgres limits connection setup, pool waits and [SQL statements](#every-daemon-statement-runs-under-the-api-logins-bounds).

The runner uses `CALL_TIMEOUT` in `afr_supervisor` for daemon calls.
`af_egress` sets outbound network timeouts, and `af_providers` sets model client timeouts.

If a runner disconnects mid-build, the daemon checks the earliest outstanding run or connection deadline.
It schedules recovery locally and records an `expiry_reaper` timer in Postgres (`afd_gateway/src/connection/departure/mod.rs`).
When a replica shuts down, it leaves that timer for another replica.

A replacement connection cancels the need to mark the host offline, but abandoned runs can still expire.
Without a replacement, `afd_runner` checks for missed heartbeats after the offline window.
If the host remains silent, the daemon records `runner_offline`, blocks new assignments and wakes fleets with parked workspaces.

At startup, the daemon also schedules a check for the earliest future run deadline (`afd_gateway/src/scheduler/lapse/mod.rs`).
Opening the wake subscription covers runs that have already expired.

### Shutdown order

1. **Identify the shutdown trigger.** `Daemon::run` uses a `biased` `select!` to handle a shutdown signal or a server exit.
   If both are ready during startup, the signal wins (`test_boot_window_sigterm`).
2. **Cancel and join tasks.** The outer `run` calls `Supervisor::shutdown` even on early return.
   The supervisor cancels the token and waits up to ten seconds across all tasks by default (`JOIN_TIMEOUT`).
3. **Close subscriptions.** `Bus::shutdown` stops each message pump, waking waiting readers with `Closed`.
   The client drains after all pumps finish.
4. **Release connections.** The caller drops its pools after `Supervisor::shutdown` returns.

Treat an abandoned task as an incomplete shutdown.
The supervisor names the task and detaches it when the deadline expires.
The task can still hold shared resources until it ends.

On the runner, the supervisor waits for the heartbeat task and workers before destroying parked sandboxes.
Tests coordinate through explicit signals and use `#[tokio::test(start_paused)]` to advance the clock.
`test_task_inventory_and_cancellation` checks that cancellation interrupts a blocked `accept()`.

### Row-lock and advisory-lock order

Check the order below before changing a write that locks several rows.
A person's chat message and a durable-task continuation both avoid locking `fleet.fleets`.
When one fleet sends work to another, the daemon locks the recipient's fleet row before its chat lane.

| Operation | Locks, in order | Statement |
|---|---|---|
| Chat message from a person | Lane advisory lock (seed 3), insert into `loops.active_turns`, update `loops.threads` if needed, cancel matching timers | [`admit_one.sql`](../../rustd/crates/daemon/afd_turns/src/sql/admit_one.sql) |
| Work sent with `fleet_steer` | Recipient fleet `FOR KEY SHARE`, lane advisory lock (seed 3), recipient chat lane `FOR NO KEY UPDATE`, sender's run `FOR SHARE` before accepting the message | [`lock_chat_scope.sql`](../../rustd/crates/daemon/afd_turns/src/sql/lock_chat_scope.sql) and [`WriteFence::holds`](../../rustd/crates/daemon/afd_fleet/src/run/write_fence.rs) |
| Return an answer to a dashboard `@fleet` message | Workspace `FOR KEY SHARE`, both fleets `FOR SHARE` in ID order, both chat lanes `FOR NO KEY UPDATE` in ID order, then settle the report | [`lock_addressed_reply.sql`](../../rustd/crates/daemon/afd_fleet/src/run/sql/lock_addressed_reply.sql) |
| Lane claim | `runner.runners` `KEY SHARE`, then fleet `KEY SHARE` and `loops.threads` `NO KEY UPDATE` (both `SKIP LOCKED`, on `idx_threads_ready_schedule`), `loops.active_turns`, the previous `loops.runs` row | `afd_fleet`'s `run/sql/run/claim_ready_lane.sql` |
| Run start | Fleet `KEY SHARE`, `runner.runners` `FOR UPDATE`, then `loops.threads`, `loops.active_turns` `FOR SHARE`, `loops.runs` insert, `fleet.tasks` | `afd_fleet`'s `run/issue/mod.rs` |
| Host-heartbeat | Single `runner.connections` row (`heartbeat_expires_at` update; zero `loops.runs` updates) | `afd_runner`'s `connections/` |
| Connection expiry or replacement | `runner.connections`, then `loops.threads` in ID order, then `loops.runs` in ID order | [`reap_expired.sql`](../../rustd/crates/daemon/afd_runner/src/connections/reap_expired.sql) and [`reap_superseded.sql`](../../rustd/crates/daemon/afd_runner/src/connections/reap_superseded.sql) |
| Stop | Fleet `KEY SHARE`, `loops.threads` `NO KEY UPDATE`; then `loops.active_turns`, `loops.runs`, the turn's gate | `afd_turns`'s `view/stop/` |
| Fold retry | `loops.threads` `NO KEY UPDATE`, `loops.runs` `FOR SHARE`, folded `loops.active_turns` rows | `afd_fleet`'s `run/sql/run/assign_inputs.sql` |
| Gate answer | Fleet `KEY SHARE`, `loops.threads` `NO KEY UPDATE`, gate, `loops.active_turns` | `afd_approval`'s `sql/resolve_gate.sql` |
| Fleet `PATCH`, archive | Fleet `FOR UPDATE` | `afd_fleet_lifecycle`'s `creation/sql/lock.sql` |
| Fleet delete | Fleet `FOR UPDATE`, then cascade to gates and `loops.threads` | `afd_fleet_lifecycle`'s `sql/delete_fleet.sql` |
| Report & task continuation | `loops.threads` (self + parent in `ORDER BY id`) → `loops.active_turns` (delete + optional continuation insert, zero `SAVEPOINT`, `fleet.fleets` unlocked) → `loops.runs` → append `loops.done_turns` + `billing.usage_events` | `afd_fleet`'s `run/sql/commit_report.sql` and `durable_task/continue_ready` |
| Direct billing settle | `billing.usage_daily`, `UPDATE`-first `fleet.activity_counters` (zero `fleet.fleets` lock), leaf `billing.wallets` (`ORDER BY tenant_id`) | `billing.usage_events_settle()` trigger |
| Checkpoint commit (normal) | Advisory `identity.lock_thread_storage(workspace_id, scope_key)`: shared workspace lock `(workspace_id, 1)` + exclusive lane/repo lock `(scope_key, 2)` | `afd_db/schema/20261108120300_identity_workspaces.sql` |
| Checkpoint key rotation / GC | Advisory `identity.lock_workspace_storage(workspace_id)`: exclusive workspace lock `(workspace_id, 1)` | `afd_db/schema/20261108120300_identity_workspaces.sql` |
| Decision reservation | Workspace, fleet `KEY SHARE`, then `loops.threads`, `loops.runs`, `fleet.tasks` and source turn `FOR SHARE` | `afd_fleet`'s `durable_task/decision/sql/issue.sql` |
| Memory capture, grant change | Fleet `FOR NO KEY UPDATE` | `afd_fleet`'s `run/sql/lock_fleet.sql`, `afd_memory`'s `src/sql/lock_capture.sql`, `src/sql/lock_access.sql` |
| Schedule create or edit | Fleet `KEY SHARE`, then an advisory lock on `uuid_hash(fleet_id)` | `afd_cron`'s `lock_fleet.sql`, `lock_fleet_in_workspace.sql` |
| Retire a revoked runner | Locks the runner row. Foreign keys remove its connections and parks and clear the runner ID on its attempts. | `afd_runner`'s `delete_runner_if_in_state.sql` |

Two fleets can finish [answering each other](user_flow.md#fleet-to-fleet-messages) at the same time.
Taking locks in ID order prevents each transaction from holding its own lane while it waits for the other.

Stop and a gate answer take the fleet before the lane, because delete holds the fleet `FOR UPDATE` and cascades to `loops.threads`.
Taking the lane first would meet delete in the opposite order (`afd_approval`'s `test_integration_resolve_behind_stop.rs`).

A claim keeps the lock on a lane it passes over because another claim just won it.
The run starting on that lane holds the runner's row and waits for the lane.
So the claim takes the runner's row before any lane (`test_integration_a_task_starts_while_another_is_assigned_to_the_same_runner`).

Durable-task continuations bypass `max_queued_turns` (see `stage_without_fleet_lock`).
The daemon settles the current turn and adds its continuation to `loops.active_turns` in one transaction, without a `SAVEPOINT`.

When a tool posts an item or creates a schedule, Postgres checks its fleet reference with `FOR KEY SHARE`.
Only `FOR UPDATE` blocks that check, so memory capture uses `FOR NO KEY UPDATE`.
The test `a_capture_and_a_tool_post_of_one_run_both_commit` checks that both operations succeed.

Two fleets can [save checkpoints](./checkpoints.md#where-the-records-live) together if they use different lanes or repository bases.
Each save shares the workspace lock and takes an exclusive lock for its lane or repository.
Key rotation and orphan cleanup require the exclusive workspace lock, so they wait until active commits finish.

### Every daemon statement runs under the API login's bounds

If two requests compete for a database row, look for Postgres code `55P03`.
It means the lock wait reached two seconds.
Code `57014` indicates cancellation, including when a statement reaches the five-second timeout.

The daemon's API pool uses the login configured by `ALTER ROLE` in `afd_db/src/login.rs`.
Both limits apply to every statement on that pool.
Transactions leave those settings unchanged.

`afd_db::error::is_bound_reached` recognizes both codes.
Callers report temporary unavailability so the client can retry.

## Limits

- A task that exceeded its shutdown deadline can still hold resources when the process exits.
- We have no measurements for two replicas processing the same expiry or for lock waits that time out.
- Concurrent runs on the same wallet can exceed its balance by the cost of one in-flight call.

## Related

- [Channels, NATS subjects and live updates](./data_flow.md)
- [Recovery after a lost NATS signal](./datastore_scaling.md#when-a-signal-is-lost)
- [Runner capacity and disconnections](./runner_fleet.md)
- [Runner processes](./runner_execution.md)
- [Usage events and wallet charges](./billing.md)
