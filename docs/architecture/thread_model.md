---
type: explanation
audience: contributor
verified: 2026-12-12
product_version: 0.110.0
executable: false
---

# Thread model

A fleet says a test failed. Which command did it run, and what did the test print?
Find the turn in chat, then use its `turn_id` to [look up the tool call](#loopsitems).

## What it is

A conversation or task runs on a **lane** (`loops.threads`), and each input on it is a **turn** staged in the hot queue (`loops.inbox`) and archived on settlement into the append-only transcript (`loops.messages`).
Each try at answering a turn is an **attempt** (`loops.runs`), and each tool call an attempt makes is an **item** (`loops.items`).
Each answer owed to a chat destination is a **delivery** (`loops.deliveries`).

Runtime loop tables and conversation records (`threads`, `runs`, `inbox`, `messages`, `items`, `deliveries`, `compactions`, `replay_receipts`, `timers`, `run_web_calls`, `subagent_roles`) all live in the `loops` Postgres schema, while runner liveness (`connections`, `parks`) lives in the `runner` schema.
This page holds their vocabulary and their key design.
Every column is declared in its file under `rustd/crates/daemon/afd_db/schema/`, so this page names only the columns that carry a design rule.

## Why it exists

One fleet owns a chat lane (`thread_type = 'chat'`), optional durable-task lanes (`thread_type = 'task'`), and cross-turn subagent lanes (`thread_type = 'subagent'`), all sharing one unified scheduler and fencing model.
Each `loops.threads` row serializes its lane, holding at most one active attempt at once (`active_run_id`) and advertising work readiness through a nullable `ready_at` timestamp.
Separating the hot queue (`loops.inbox`, pruned on settlement) from the append-only cold transcript (`loops.messages`) keeps scheduling index scans compact while preserving accepted work across process or bus loss.

Naming, timestamp and identifier rules live in [Postgres schemas](postgres_schemas.md) and the SQL standard.

## How it behaves

### loops.threads and runner.parks

One chat thread per fleet is written when the fleet is created (`20261108123200_loops_threads.sql`), with `id = fleet_id` and `thread_type = 'chat'`.
Each durable task attaches 1:1 onto its own lane (`id = task_id`, `thread_type = 'task'`, `fk_tasks_thread`).
Deleting the fleet cascades to every lane through `fleet_id`.

Each lane carries `status`, `fencing_token`, `active_run_id`, `active_connection_id`, `head_checkpoint_id`, `ready_at`, `parent_thread_id`, `role_name`, `model_override`, and `workspace_mode`, running with `fillfactor = 70` for in-place Heap-Only Tuple (HOT) updates.
`required_tags` stays solely on `fleet.fleets` and is joined at claim time so runner tag edits apply immediately.

`fencing_token` rises once per assignment, and every mutation from a run (report, usage report, inbox fold, and checkpoint commit) checks both `fencing_token` and `active_run_id` ([assignment and the fence](data_flow.md#assignment-and-the-fence)).
The scheduler indexes ready rows through the partial index `idx_threads_ready_schedule ON loops.threads (ready_at ASC, id ASC) WHERE ready_at IS NOT NULL` and claims disjoint rows across concurrent assigners with `FOR NO KEY UPDATE SKIP LOCKED`.

Warm sandbox affinity lives in `runner.parks` (`20261108123700_runner_parks.sql`, keyed by `thread_id`, `fillfactor = 70`), keeping runner affinity decoupled from the hot lane row.
When an eligible chat run finishes `processed` or `sleeping`, `agentsfleet-runner` syncs the guest filesystem and stops the Firecracker monitor.
The host keeps the ext4 `/workspace` disk image locally until `expires_at` ([parking between runs](runner_execution.md#parking-between-runs)).

Durable tasks never park their local disk.
The next chat turn routes back to that runner and mounts the warm disk without fetching a Cloudflare R2 checkpoint.
Runs whose policy includes no sandbox tools (`needs_sandbox() == false`) skip Firecracker and run directly in `guffbolt`.

### loops.subagent_roles and cross-turn subagents

Reusable custom subagent roles live in `loops.subagent_roles` (`20261207140000_loops_subagent_roles.sql`), scoped by `root_thread_id` with unique `(root_thread_id, name)` (duplicate names refuse with HTTP 409 `UZ-SUBAGENT-002`). Built-in types provide `research`, `coder`, and `verifier`.

- **Privilege intersection and caps.** Every `define_subagent` and `invoke_subagent` intersects requested tools, egress, secrets, and `model_override` against the parent's `ExecutionPolicy` (HTTP 403 `UZ-SUBAGENT-003`). Depth caps at `2` and concurrent open subagents cap at `8` (HTTP 400 `UZ-SUBAGENT-001`).
- **Workspace isolation.** `inherit` opens a read-only clone; `share` branches onto `agentsfleet/subagent/<child_id>` and carries its diff overlay to the waking parent via runner-mediated patch merge; `branch` keeps an independent branch and checkpoint lineage.
- **Transactional wakeup and recursive cancellation.** Child settlement, child `Ending::Waiting`, or child boot failure atomically inserts a fenced `subagent_msg` into the parent's `loops.inbox` while cancelling matching `loops.timers`. `manage_subagents(kill | kill_all)` runs a recursive Common Table Expression (CTE) under lane locks, cancelling descendants and emitting `Down::Cancel`. Child `billing.usage_events` debit the tenant's `billing.wallets` row directly via `billing.usage_events_settle()` and roll up into the owning durable task's `used_model_nanos`.

### loops.inbox and loops.messages

Incoming messages are admitted into the hot queue `loops.inbox` (`20261108125100_loops_inbox.sql`) without locking `fleet.fleets`.
Intake sets `ready_at` on an idle thread (or emits `Down::InboxReady` to an already running attempt), cancels matching `loops.timers` in the same transaction, and broadcasts `Subject::LaneReady`.
When an attempt settles a turn, the commit deletes the settled row from `loops.inbox` and appends the immutable completed record into `loops.messages` (`20261108125105_loops_messages.sql`), preserving `id` (`turn_id`) and keyset pagination for `/turns` and `/turns/{turn_id}/items/{item_id}` via read adapters.

A history-only receipt, such as a model change, writes directly into `loops.messages` with no producer, so nothing runs it.
The change writes it on its own transaction (`afd_turns::view::activity::record_on`).
`afd_turns::view::activity::commit` commits that transaction, then tells open tails; a refused commit announces nothing.

Chat requests may store `images` beside `message` in `request_json`, and the retry digest includes them.
An image sent during a live run stays queued in `loops.inbox` for its own turn, so the model receives the complete message.

To trace a retry or find the answer, follow these fields across both tables.

- **Order.** `sequence` orders a lane's turns across `loops.inbox` and `loops.messages`.
- **Retry key.** `producer` and `payload_digest` are set or NULL together, and `producer_key` requires `producer`. `UNIQUE (thread_id, producer, producer_key)` deduplicates matching digests and refuses mismatched replays with HTTP 409.
- **Reply route.** `reply_provider` and `reply_address` are both set or both NULL, and intake freezes them.
- **Attempt stamps.** `run_fence` names the assignment that took the turn as its head, and `input_run_id` and `input_fence` name the attempt that folded it in.
- **Answer.** `tool_calls` is a summary, and `loops.items` holds the detail.

Both `loops.inbox` and `loops.messages` cascade from `loops.threads`, and `loops.messages.workspace_id` cascades from `identity.workspaces`.
`loops.inbox` nulls `durable_task_id` on `fleet.tasks` deletion, and `runner.checkpoint_heads.head_checkpoint_id` references `runner.checkpoints` via `turn_id`.
Durable-task continuations insert into `loops.inbox` inside the flat settlement transaction (`loops.threads` → `loops.inbox` → `loops.runs`) with no `SAVEPOINT` and without locking `fleet.fleets`.

Triggers on `loops.inbox` and `loops.messages` count each opened turn once in `fleet.activity_counters.event_count`.
On each `billing.usage_events` insert, `billing.usage_events_settle()` updates `billing.usage_daily`, `fleet.activity_counters.budget_used_nanos`, and `billing.wallets` in that same transaction.

Every wake-up source drops work into `loops.inbox` under a daemon-minted Universally Unique Identifier version 7 (UUIDv7) `id`.
Those sources include user chat, connector webhooks, scheduled timers, subagent rollups, and approval decisions.
Once the answer exists, the daemon deletes that row from `loops.inbox` and inserts it into append-only `loops.messages` with the same `id`.

Because both tables share that UUIDv7, `turn_id` on `loops.runs`, `loops.items`, `loops.deliveries`, and `billing.usage_events` stays stable forever.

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
`timer_type` distinguishes user/agent timers (`one_shot`, `cron`) from internal system timers (`wait_recheck`, `expiry_reaper`, `approval_sweep`, `head_refresh_retry`).

`TimerDispatcher` uses `idx_timers_due` to find up to 64 timers with `fire_at <= statement_timestamp()`.
It claims them with `FOR UPDATE SKIP LOCKED` so other workers skip those rows.
It updates internal timers in the same transaction.

For a one-shot or cron timer, the dispatcher reserves the row for 30 seconds while it queues the turn.
If the dispatcher fails, another worker can reclaim the row when that claim window expires.
The turn's retry key prevents the second worker from creating a duplicate.

After queuing the turn, the dispatcher checks that it still holds the claim.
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

### loops.runs

One row per try at a thread's head turn (`20261108123210_loops_runs.sql`), with statuses `active`, `reported`, `expired` and `stopped`.
An attempt copies its scope and its turn's intake time, so billing and history read without a join.
`active_connection_id` links an active attempt to its host's `runner.connections` heartbeat, so steady-state heartbeats update only `runner.connections.heartbeat_expires_at` and issue zero mid-run updates on `loops.runs`.
`cancel_requested_at` is the durable Stop mark, and `billed_at` records bounded runtime settlement when an attempt finishes or is bulk-reaped on connection expiry.

`runner_id` and `active_connection_id` are the foreign keys (`ON DELETE SET NULL`).
A settled attempt is history that outlives its fleet, turn and task, so those ids are held without a foreign key.

### loops.items

One row per tool call a run made, written when the call finishes (`20261108125110_loops_items.sql`).
`kind` is `tool_call` or `edit`, and `status` is `succeeded` or `failed` (`af_wire::tool_detail::{ItemKind, ItemStatus}`).
For an edit, `changes` holds `[{path, added, removed}]`.

The unique key `(run_id, sequence)` prevents duplicate records when the runner retries a post.
Side-effecting tool calls (`loops.items.idempotency_key`) and paid web calls (`loops.run_web_calls.idempotency_key`) store a Secure Hash Algorithm 256-bit (SHA-256) digest of the call.
If a replacement run repeats that call after a crash, `agentsfleetd` looks up the digest and returns the stored `answer` or `response`.

An item survives the move from `loops.inbox` to `loops.messages`, keeping large tool outputs out of the chat transcript table.
Deleting an attempt clears `run_id`, and `fencing_token` still identifies the assignment within the lane.
Deleting the lane removes its items through `thread_id` ([item schema](../../rustd/crates/daemon/afd_db/schema/20261108125110_loops_items.sql)).

### loops.deliveries

One row per outbound reply owed to an external connector destination (`20261108122700_loops_deliveries.sql`).
Web user interface (UI) and command-line interface (CLI) chat write zero rows here.
Connector turns for Slack, GitHub, Linear, Jira, or Zoho queue one row per turn, ordered by `sequence` within each `(provider, workspace_id)` lane.

Each time the zero-idle `afd_outbound` worker claims a [delivery](data_flow.md#outbound-deliveries), it writes a fresh `receipt`.
Every later write must match that receipt so a lapsed worker cannot overwrite the outcome.

Deleting the fleet removes its deliveries through `fleet_id`.
`UNIQUE (fleet_id, turn_id)` allows one delivery per turn so retries never double-post.
`turn_id` has no foreign key because a connector notice can need delivery without a corresponding turn.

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
