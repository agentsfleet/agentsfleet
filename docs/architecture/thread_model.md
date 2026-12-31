---
type: explanation
audience: contributor
verified: 2026-12-29
executable: false
---

# Thread model

To see why a command failed, find the turn in chat.
Use its `turn_id` to [look up the tool call](#loopsitems) and read its output.

## What it is

A fleet runs its chat, durable tasks and subagents on separate **lanes**.
A lane handles one attempt at a time.
A task can therefore keep working while the fleet answers a chat message.

| Record | What it tracks | Postgres table |
|---|---|---|
| Lane | A queue of work that must run in order | `loops.threads` |
| Turn | A message or event, from arrival through completion | `loops.active_turns`, then `loops.done_turns` |
| Attempt | One run that tries to answer the turn | `loops.runs` |
| Item | A tool call during a run | `loops.items` |
| Delivery | An answer due to an external app | `loops.done_app_turns` |

## Why it exists

The scheduler checks `ready_at` to find work and `active_run_id` to identify the current attempt.
Moving finished turns out of the queue keeps scheduling scans small.
Postgres keeps both queued work and history if a process stops or the message bus loses a signal.

Naming, timestamp and identifier rules live in [Postgres schemas](postgres_schemas.md) and the SQL standard.

## How it behaves

### loops.threads and runner.parks

The daemon creates one [chat thread](../../rustd/crates/daemon/afd_db/schema/20261108123200_loops_threads.sql) per fleet.
Its `id` equals `fleet_id`.
Each durable task gets a separate thread with `id = task_id` (`fk_tasks_thread`).

`thread_type` distinguishes `chat`, `task` and `subagent`.
Deleting the fleet removes all its lanes through `fleet_id`.
The scheduler reads `required_tags` from `fleet.fleets` when it claims a lane, so tag changes apply at the next claim.

Postgres leaves room on each page for updates with `fillfactor = 70`.
For the full set of columns, see the thread schema.

`fencing_token` rises once per assignment, and every run mutation checks both `fencing_token` and `active_run_id` ([assignment and the fence](data_flow.md#assignment-and-the-fence)).
The partial index `idx_threads_ready_schedule` tracks `loops.threads (ready_at ASC, id ASC) WHERE ready_at IS NOT NULL`.
Concurrent assigners claim disjoint rows with `FOR NO KEY UPDATE SKIP LOCKED`.

The [`runner.parks` table](../../rustd/crates/daemon/afd_db/schema/20261108123700_runner_parks.sql) maps a chat thread to the host that kept its workspace disk.
Each `thread_id` has at most one reservation, with an `expires_at` deadline.
Updating that reservation leaves the thread row untouched.

For an eligible `processed` or `sleeping` turn, the runner [stops the guest](runner_execution.md#parking-between-runs) and keeps its ext4 disk.
A matching turn on that host can reuse the disk without fetching a checkpoint.
Durable tasks use their own checkpoints.

When the policy needs no sandbox tools, `needs_sandbox()` returns false and the runner can skip Firecracker.

### loops.subagent_roles and cross-turn subagents

In the [`scout` fixture](../../tests/fixtures/fleets/scout.json), a role gives a subagent a name and a prompt.
`invoke_subagent` selects a role by `type_name`.
If you omit it, the child starts with its task prompt alone.

The daemon stores roles in `loops.subagent_roles` (`20261207140000_loops_subagent_roles.sql`).
Reusing a name within the same `root_thread_id` returns HTTP 409 (`UZ-SUBAGENT-002`).

A child inherits the parent's tools, Model Context Protocol (MCP) servers and secrets, except for durable-task tools.
At depth 2 it also loses the tools for spawning children.
A `model_override` outside the parent's policy returns HTTP 403 (`UZ-SUBAGENT-003`).

The [daemon](../../rustd/crates/daemon/afd_fleet/src/subagent/mod.rs) limits nesting to two levels and allows eight open subagents.
Exceeding either limit returns HTTP 400 (`UZ-SUBAGENT-001`).

| Workspace mode | Files and changes |
|---|---|
| `inherit` | The child gets a disposable clone. Its repository access stays read-only for all descendants. |
| `branch` | The child keeps an independent branch and its own checkpoints. |
| `share` | The runner uses `agentsfleet/subagent/<child_id>` and passes the child's changes to the parent as a patch. |

When the child finishes, asks a question or fails to start, the daemon adds a `subagent_msg` turn to the parent’s queue.
The `producer` field records `subagent_message`.
The same transaction cancels matching timers.

The runner identifies the sender from the turn actor in both live and historical messages.
A child sees its own lane and its parent's lane. The parent can match each result with its source even when replies arrive out of order.

A lane can send itself a note. The runner labels the note with its source and the current lane.
Each delivery queues a new turn, which can incur model and runtime charges.

The `kill` and `kill_all` actions of `manage_subagents` follow the descendant tree and send `Down::Cancel`.
The billing trigger debits the shared wallet for the child's usage.
A durable task includes its children's model costs in `used_model_nanos`.

### loops.active_turns and loops.done_turns

The daemon puts a person's chat message in `loops.active_turns` without locking `fleet.fleets`.
It sets `ready_at` on an idle thread and cancels matching timers in the same transaction.
A `Subject::LaneReady` notification wakes the scheduler, while `Down::InboxReady` alerts an active runner.

For messages between fleets, see the [lock order](concurrency.md#row-lock-and-advisory-lock-order).

When a turn settles, the daemon moves its row to the append-only `loops.done_turns` table.
The same `turn_id` still identifies the turn in `/turns` and `/turns/{turn_id}/items/{item_id}`.

A history-only receipt, such as a model change, writes directly into `loops.done_turns` with no producer, so nothing runs it.
The daemon calls `afd_turns::view::activity::record_on` within the change's transaction.
Only a successful commit notifies subscribers.

A message with attachments stores file identifiers in `request_json.uploads`.
The retry digest covers the message and those identifiers.
Before accepting the turn, `admit_one.sql` checks each upload's workspace, fleet and `stored_at` timestamp.

Messages with attachments and [dashboard messages addressed to another fleet](user_flow.md#fleet-to-fleet-messages) each need a separate run.
The active run [stops reading new messages](data_flow.md#reports-and-folded-messages) when it encounters `uploads` or `reply_to_fleet_id` in `request_json`.

To trace a retry or find the answer, follow these fields across both tables.

- **Order.** `sequence` orders a lane's turns across `loops.active_turns` and `loops.done_turns`.
- **Retry key.** `producer` and `payload_digest` are set or NULL together, and `producer_key` requires `producer`. `UNIQUE (thread_id, producer, producer_key)` deduplicates matching digests and refuses mismatched replays with HTTP 409.
- **Reply route.** `reply_provider` and `reply_address` are both set or both NULL, and intake freezes them.
- **Attempt stamps.** `run_fence` names the assignment that took the turn as its head, and `input_run_id` and `input_fence` name the attempt that folded it in.
- **Answer.** `tool_calls` is a summary, and `loops.items` holds the detail.

Both `loops.active_turns` and `loops.done_turns` cascade from `loops.threads`, and `loops.done_turns.workspace_id` cascades from `identity.workspaces`.
`loops.active_turns` nulls `durable_task_id` on `fleet.tasks` deletion, and `runner.checkpoint_heads.head_checkpoint_id` references `runner.checkpoints` via `turn_id`.
Durable-task continuations insert into `loops.active_turns` inside the flat settlement transaction (`loops.threads` → `loops.active_turns` → `loops.runs`) with no `SAVEPOINT` and without locking `fleet.fleets`.

Triggers on `loops.active_turns` and `loops.done_turns` count each opened turn once in `fleet.activity_counters.event_count`.
On each `billing.usage_events` insert, `billing.usage_events_settle()` updates `billing.usage_daily`, `fleet.activity_counters.budget_used_nanos`, and `billing.wallets` in that same transaction.

The daemon assigns a version 7 universally unique identifier (UUIDv7) to each turn.
Runs, items, deliveries and usage records refer to that identifier across the move to history.

`af_core::turn::status` defines the stored statuses.

| Status | Meaning |
|---|---|
| `queued` | Accepted; no run has opened it |
| `received` | Opened; a run holds it |
| `recorded` | History-only; never runs |
| `processed` | Answered |
| `fleet_error` | The run failed, or lapsed with no holder left to report |
| `gate_blocked` | The daemon refused the assigned work, so no runner reports it |
| `waiting` | The run asked the person a question; the answer arrives as a new turn |
| `sleeping` | The run yielded on an armed `loops.timers` sleep and released its runner slot until fire or early-cancel |
| `cancelled` | A person pressed Stop |

### loops.timers

One row per armed timer, recurring cron, or internal liveness sweep (`20261207120000_loops_timers.sql`).
`timer_type` distinguishes user/agent timers (`one_shot`, `cron`) from internal system timers (`wait_recheck`, `expiry_reaper`, `head_refresh_retry`).

`TimerDispatcher` uses `idx_timers_due` to find up to 64 timers with `fire_at <= statement_timestamp()`.
It claims them with `FOR UPDATE SKIP LOCKED` so other workers skip those rows.
It updates internal timers in the same transaction.

For a one-shot or cron timer, the dispatcher reserves the row for 30 seconds while it queues the turn.
If the dispatcher fails, another worker can reclaim the row when that claim window expires.
The turn's retry key prevents the second worker from creating a duplicate.

After queuing the turn, the dispatcher checks that it still holds the claim.
It sets `fired_at` for one-shot timers and schedules that have reached their final occurrence.
Otherwise, it advances `fire_at` to the next future occurrence, including any timing offset.

The runner distinguishes a timer firing from a scheduled or manual run.
Both can create follow-up timers and schedules. Each has its own ID and can incur additional usage.

A new turn can cancel a timer before it fires.
In `afd_turns`, `admit_one.sql` and `Turns::stage` set `cancelled_at` in the same transaction that accepts the turn.
That prevents the dispatcher from firing a cancelled timer.

Any sender can cancel a timer with `cancel_condition = 'any'`.
For `(cancel_condition = 'sender' AND cancel_sender_id = $sender_id)`, only the named sender can cancel it this way.

Deleting a schedule also removes its cron timers through `fleet.schedules (id) ON DELETE CASCADE`.
Finishing a durable task cancels its timers with `daemon = false`.

A unique index allows only one active system timer of each type across the cluster.
It covers `(timer_type) WHERE workspace_id IS NULL AND cancelled_at IS NULL AND fired_at IS NULL`.

### loops.runs

One row per try at a thread's head turn (`20261108123210_loops_runs.sql`), with statuses `active`, `reported`, `expired` and `stopped`.
An attempt copies its scope and its turn's intake time, so billing and history read without a join.

The daemon renews all active attempts on a host by updating `runner.connections.heartbeat_expires_at`.
Each attempt points to that row through `active_connection_id`.
A heartbeat leaves individual `loops.runs` rows untouched.

`cancel_requested_at` records a stop request.
`billed_at` records when the daemon settled runtime charges after completion or connection expiry.

`runner_id` and `active_connection_id` are the foreign keys (`ON DELETE SET NULL`).
A settled attempt is history that outlives its fleet, turn and task, so those ids are held without a foreign key.

### loops.items

One row per tool call a run made, written when the call finishes (`20261108125110_loops_items.sql`).
`kind` is `tool_call` or `edit`, and `status` is `succeeded` or `failed` (`af_wire::tool_detail::{ItemKind, ItemStatus}`).
For an edit, `changes` holds `[{path, added, removed}]`.

The unique key `(run_id, sequence)` prevents duplicate records when the runner retries a post.
Side-effecting tool calls (`loops.items.idempotency_key`) and paid web calls (`loops.run_web_calls.idempotency_key`) store a Secure Hash Algorithm 256-bit (SHA-256) digest of the call.
If a replacement run repeats that call after a crash, `agentsfleetd` looks up the digest and returns the stored `answer` or `response`.

An item survives the move from `loops.active_turns` to `loops.done_turns`, keeping large tool outputs out of the chat transcript table.
Deleting an attempt clears `run_id`, and `fencing_token` still identifies the assignment within the lane.
Deleting the lane removes its items through `thread_id` ([item schema](../../rustd/crates/daemon/afd_db/schema/20261108125110_loops_items.sql)).

### loops.done_app_turns

One row per outbound reply owed to an external app destination (`20261108122700_loops_done_app_turns.sql`).
Web user interface (UI) and command-line interface (CLI) chat write zero rows here.
App turns for Slack, GitHub, Linear, Jira, or Zoho queue one row per turn, ordered by `sequence` within each `(provider, workspace_id)` lane.

Each time the `afd_outbound` worker claims a [delivery](data_flow.md#outbound-deliveries), it writes a fresh `receipt`.
Every later write must match that receipt so a lapsed worker cannot overwrite the outcome.

Deleting the fleet removes its deliveries through `fleet_id`.
An app notice can need delivery without a corresponding turn, so `turn_id` has no foreign key.

`UNIQUE (fleet_id, turn_id)` limits each turn to one delivery row.
If the worker stops after the provider accepts a post but before recording success, a retry can post the answer twice.

### loops.compactions and loops.replay_receipts

`loops.compactions` holds one fleet's private working summary, one row per thread.
Only a context compaction writes it, fenced by the run, and it cascades from the thread.

`loops.replay_receipts` holds every retry key, keyed `(scope, operation_id)`.
It is append-only and has no foreign keys, so a key outlives what it created.
`runner.history` records runner events, not conversations, so it stays in the `runner` schema.

## Limits

- Two turn references carry no foreign key; [Postgres schemas](postgres_schemas.md#limits) lists them.
- `loops.runs` names no fleet or turn by foreign key, so a fleet purge deletes its active attempts in its own statement.
- Nothing deletes `runner.history` rows or settled runs; no retention policy exists.
- `durable_task_activity` has no length cap in the schema.

## Related pages

- [Interactive Data Model (`data_model.html`)](./data_model.html)
- [Schema names and what deletion removes](postgres_schemas.md)
- [How a turn moves from intake to answer](data_flow.md)
- [Runner stream protocol (HTTP/3, HTTP/2, `Down::Run`, `Up::Report`)](runner_protocol.md)
- [Runner processes, Firecracker sandboxes, and `agentsfleet-guest`](runner_execution.md#process-model)
- [Durable tasks (`fleet.tasks`, `task_items`, `task_inputs`, `task_commits`)](durable_tasks.md)
- [How the turn queue scales](datastore_scaling.md)
- [Which checkpoint a turn can resume from](checkpoints.md)
