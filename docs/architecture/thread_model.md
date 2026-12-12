---
type: explanation
audience: contributor
verified: 2026-12-09
product_version: 0.99.0
executable: false
---

# Thread model

A fleet says a test failed. Which command did it run, and what did the test print?
Find the turn in chat, then use its `turn_id` to [look up the tool call](#threaditems).

## What it is

A **lane** is a queue of work for a conversation, durable task or subagent. Each input is a **turn**.
The daemon keeps waiting turns in `exec.inbox` and moves completed turns into `exec.messages`.

| What to look for | Where to look |
|---|---|
| Which runner holds the work | `exec.lanes` tracks the active attempt. `runner.connections` holds the host lease. |
| Each try at answering a turn | `exec.attempts` records one **attempt** per run |
| The command that ran a test and its output | `thread.items` stores the tool call as an **item** |
| A reply the fleet owes a chat destination | `thread.deliveries` records the **delivery** |

The `thread` schema also tracks summaries, retries, timers and web calls in `compactions`, `replay_receipts`, `timers` and `run_web_calls`.
The `runner` schema tracks sandboxes that runners can reuse in `runner.parks`.
See `rustd/crates/daemon/afd_db/schema/` for the full column definitions.

## Why it exists

Every fleet has one chat lane (`chat`). Durable tasks (`task`) and subagents that work across turns (`subagent`) each get their own lane.
That lets a fleet answer questions while a task repairs a failing test.

The scheduler allows one active attempt per lane, tracked by `active_attempt_id`.
An idle lane with waiting work sets `ready_at`.
Moving settled turns to `exec.messages` keeps the scheduling index small and preserves the conversation across restarts.

Naming, timestamp and identifier rules live in [Postgres schemas](postgres_schemas.md) and the SQL standard.

## How it behaves

### exec.lanes and runner.parks

When the daemon creates a fleet, it adds a chat lane with `id = fleet_id` and `lane_type = 'chat'` (`20261108123200_exec_lanes.sql`).
Each durable task gets its own lane with `id = task_id` and `lane_type = 'task'` (`fk_durable_tasks_lane`).
Deleting the fleet deletes every lane through `fleet_id`.

To find the current owner of a lane, check `status`, `active_attempt_id` and `active_conn_id`.
The scheduler increases `fencing_token` each time it assigns the lane.
This gives the new attempt a number that earlier attempts cannot reuse.

The daemon checks [both the token and the attempt identifier](data_flow.md#assignment-and-the-fence) before accepting a run's writes.
That includes reports, usage, taking more input from the inbox and saving a checkpoint.
A late report from a previous attempt cannot overwrite the current result.

The scheduler looks for lanes with a `ready_at` time using `idx_lanes_ready_schedule ON exec.lanes (ready_at ASC, id ASC) WHERE ready_at IS NOT NULL`.
With `FOR NO KEY UPDATE SKIP LOCKED`, concurrent schedulers skip lanes another scheduler has claimed.
Each claim reads `required_tags` from `fleet.fleets` so runner tag edits apply immediately.

Postgres leaves space on each page with `fillfactor = 70`.
That lets it update eligible lane rows on the same page without adding index entries, a heap-only tuple (HOT) update.

`runner.parks` records where a runner can reuse a sandbox without changing the lane row.
It uses `lane_id` as its key and also sets `fillfactor = 70` (`20261108123700_runner_parks.sql`).

### exec.subagent_roles and cross-turn subagents

A fleet might ask a `coder` to fix the failing test and a `verifier` to check the result.
Those roles and `research` come built in.
Each child lane records `parent_lane_id`, `role_name`, `model_override` and `workspace_mode`.

A custom role belongs to one root lane (`root_lane_id`) in `exec.subagent_roles` (`20261207140000_exec_subagent_roles.sql`).
The pair `(root_lane_id, name)` must be unique.
Reusing a name under the same root returns HTTP 409 `UZ-SUBAGENT-002`.

Both `define_subagent` and `invoke_subagent` check the requested tools, outbound network access, secrets and `model_override` against the parent's `ExecutionPolicy`.
Asking for more access returns HTTP 403 `UZ-SUBAGENT-003`.
Exceeding depth `2` or `8` open subagents at once returns HTTP 400 `UZ-SUBAGENT-001`.

The workspace mode determines where the child's changes go.

- `inherit` opens a read-only clone.
- `share` creates `agentsfleet/subagent/<child_id>`.
  When the parent wakes, the runner merges the child's changes as a patch.
- `branch` keeps the child's branch and saved checkpoints independent.

A child wakes its parent when it finishes, waits for input (`Ending::Waiting`) or fails to start.
The daemon checks ownership and adds a `subagent_msg` to the parent's `exec.inbox`.
It cancels matching `thread.timers` in the same transaction.

`manage_subagents(kill | kill_all)` locks the lanes and uses a recursive SQL query to find and cancel descendants.
It sends `Down::Cancel` to stop the work.
The child's `billing.usage_events` count toward the shared `TenantTranche` and the owning durable task's `used_model_nanos`.

### exec.inbox and exec.messages

The daemon adds new messages to `exec.inbox` (`20261108125100_exec_inbox.sql`) without locking `fleet.fleets`.
It cancels matching `thread.timers` in the same transaction.

An idle lane gets a `ready_at` time. An active attempt receives `Down::InboxReady`.
The daemon also broadcasts `Subject::LaneReady`.

When the attempt finishes, one transaction moves the completed turn from `exec.inbox` to `exec.messages` (`20261108125105_exec_messages.sql`).
The turn keeps its `id` (`turn_id`). The read API uses stable identifiers for `/turns` and `/turns/{turn_id}/items/{item_id}`.

A change of model needs a place in history without starting a run.
`afd_turns::view::activity::record_on` writes a receipt directly to `exec.messages` in the transaction that changes the model.
The receipt has no producer, the field that identifies a source of work.

`afd_turns::view::activity::commit` tells connected readers about the change only after the transaction commits.
If the commit fails, readers get no announcement.

Chat requests may store `images` beside `message` in `request_json`, and the retry digest includes them.
An image sent during a live run stays queued in `exec.inbox` for its own turn, so the model receives the complete message.

To trace a retry or find the answer, follow these fields across both tables.

- `sequence` orders a lane's turns.
- `producer` and `payload_digest` appear together.
  The digest is a fingerprint of the input.
  A `producer_key` can identify retries from that source.
- `UNIQUE (lane_id, producer, producer_key)` prevents a retry with the same key from creating a second turn.
  Reusing the key with a different digest returns HTTP 409.
- The daemon sets `reply_provider` and `reply_address` together at intake or leaves both empty.
  The destination stays fixed.
- `run_fence` identifies the assignment that started with this turn.
  If an active attempt took it as extra input, `input_run_id` and `input_fence` identify that attempt.
- `tool_calls` summarizes the work.
  To find the test command and output, open `thread.items`.

Deleting a lane removes its rows from both tables through `ON DELETE CASCADE`.
`exec.messages` also references `identity.workspaces` directly.
`resumes_turn_id` identifies the earlier turn without a foreign key.

For checkpoint recovery, `runner.checkpoint_heads` links `(head_checkpoint_id, turn_id)` to `runner.checkpoints`.
Deleting a checkpoint clears that reference.
The lane's own `head_checkpoint_id` has no foreign key.

The daemon can queue a durable task's next turn in the transaction that finishes the current attempt.
It takes locks in order from `exec.lanes` to `exec.inbox` to `exec.attempts`.
It uses no `SAVEPOINT` and takes no lock on `fleet.fleets`.

When a turn opens, an `exec.inbox` trigger increments `fleet.activity_counters.event_count`.
Every two seconds, `billing.settle_usage_events` updates `budget_used_nanos` and counts any remaining `attempt_opened` events.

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
| `sleeping` | The run yielded on an armed `thread.timers` sleep and released its runner slot until fire or early-cancel |
| `cancelled` | A person pressed Stop |

### thread.timers

Each active timer has a row in `thread.timers` (`20261207120000_thread_timers.sql`).
For people and agents, `timer_type` is `one_shot` or `cron`.
Internal checks use `wait_recheck`, `lease_reaper`, `approval_sweep` or `head_refresh_retry`.

`TimerDispatcher` uses `idx_timers_due` to find up to 64 timers with `fire_at <= statement_timestamp()`.
It claims them with `FOR UPDATE SKIP LOCKED` so other workers skip those rows.
It updates internal timers in the same transaction.

For a one-shot or cron timer, the dispatcher reserves the row for 30 seconds while it queues the turn.
If the dispatcher fails, another worker can reclaim the row when that lease expires.
The turn's retry key prevents the second worker from creating a duplicate.

After queuing the turn, the dispatcher checks that it still holds the lease.
It sets `fired_at` for one-shot timers and schedules that have reached their final occurrence.
Otherwise, it advances `fire_at` to the next future occurrence, including any timing offset.

A new turn can cancel a timer before it fires.
In `afd_turns`, `admit_one.sql` and `Turns::stage` set `cancelled_at` in the same transaction that accepts the turn.
That prevents the dispatcher from firing a cancelled timer.

Any sender can cancel a timer with `cancel_condition = 'any'`.
For `(cancel_condition = 'sender' AND cancel_sender_id = $sender_id)`, only the named sender can cancel it this way.

Deleting a schedule also removes its cron timers through `fleet.schedules (id) ON DELETE CASCADE`.
Finishing a durable task cancels its timers with `daemon = false`.

A unique index allows only one active system timer of each type across the cluster.
It covers `(timer_type) WHERE workspace_id IS NULL AND cancelled_at IS NULL AND fired_at IS NULL`.

### exec.attempts

Each try at the first turn in a lane creates a row in `exec.attempts` (`20261108123210_exec_attempts.sql`).
An attempt can be `active`, `reported`, `expired` or `stopped`.
It copies the scope and intake time so billing and history can read both without joining tables.

`active_conn_id` links the attempt to the host's connection lease, which expires unless the host keeps checking in.
Each heartbeat updates only `runner.connections.lease_expires_at`.
The attempt row stays unchanged between those updates.

`cancel_requested_at` records when a person pressed **Stop**.
`billed_at` records when the daemon billed the attempt for its bounded runtime.
That can happen when the run finishes or when the connection expires and the daemon closes all its active attempts.

Deleting the corresponding runner or connection clears `runner_id` or `active_conn_id` through `ON DELETE SET NULL`.
A finished attempt keeps its fleet, turn and task identifiers even after deletion because those identifiers have no foreign keys.

### thread.items

To investigate a failed test, find the `thread.items` rows for its `turn_id`.
Check `arguments` and `output` for the command and result. Use `run_id` and `sequence` to follow calls in order within one attempt.

Each finished tool call has a `kind` of `tool_call` or `edit` and a `status` of `succeeded` or `failed` (`af_wire::tool_detail::item`).
For an edit, `changes` holds `[{path, added, removed}]`.
The unique key `(run_id, sequence)` prevents duplicate records when the runner retries a post.

An item survives the move from `exec.inbox` to `exec.messages`.
Deleting an attempt clears `run_id`, and `fencing_token` still identifies the assignment within the lane.
Deleting the lane removes its items through `lane_id` ([item schema](../../rustd/crates/daemon/afd_db/schema/20261108125110_thread_items.sql)).

### thread.deliveries

Each `thread.deliveries` row tracks one answer that the fleet owes a destination (`20261108122700_thread_deliveries.sql`).
The worker sends replies to Slack, GitHub, Linear, Jira and Zoho.
It processes replies in `sequence` order within each `(provider, workspace_id)` pair.

Each time a worker claims a [delivery](data_flow.md#outbound-deliveries), it writes a fresh `receipt`.
Later writes must match that receipt so a previous worker cannot change the outcome.

Deleting the fleet removes its deliveries through `fleet_id`.
`UNIQUE (fleet_id, turn_id)` allows one delivery per turn.
`turn_id` has no foreign key because a Slack notice can need delivery without a corresponding turn.

### thread.compactions and thread.replay_receipts

`thread.compactions` holds one private working summary per thread.
Only the current run can update the summary when it shortens the conversation.
Deleting the thread removes the summary.

`thread.replay_receipts` records each retry key as `(scope, operation_id)`.
It only accepts new rows and has no foreign keys, so each key survives deletion of the record it created.
For events about the runner itself, check `runner.history`.

## Limits

- [Postgres schemas](postgres_schemas.md#limits) lists turn references without foreign keys.
- A fleet purge deletes active attempts in a separate statement because `exec.attempts` has no foreign key to a fleet or turn.
- No retention policy removes `runner.history` rows or finished attempts.
- The schema sets no length limit for `durable_task_activity`.

## Related pages

- [Schema names and what deletion removes](postgres_schemas.md)
- [How a turn moves from intake to answer](data_flow.md)
- [How the turn queue scales](datastore_scaling.md)
- [Which checkpoint a turn can resume from](checkpoints.md)
