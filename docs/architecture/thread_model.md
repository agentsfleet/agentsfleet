---
type: explanation
audience: contributor
verified: 2026-12-09
product_version: 0.99.0
executable: false
---

# Thread model

Read this to trace a message, find the output of a failed test or check which records survive a deletion.

## What it is

A **lane** is a queue of work for a conversation, durable task or subagent. Each input is a **turn**.
The daemon keeps waiting turns in `exec.inbox` and moves completed turns into `exec.messages`.

| What to look for | Where to look |
|---|---|
| Which runner holds the work | `exec.lanes` tracks the active attempt. `runner.connections` holds the host lease. |
| Each try at answering a turn | `exec.attempts` records one **attempt** per run |
| The command that ran a test and its output | `thread.items` stores the tool call as an **item** |
| A reply the fleet owes a chat destination | `thread.deliveries` records the **delivery** |

The `thread` schema also holds `compactions`, `replay_receipts`, `timers` and `run_web_calls`.
The `runner` schema tracks parked sandboxes in `runner.parks`.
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

One chat lane per fleet is written when the fleet is created (`20261108123200_exec_lanes.sql`), with `id = fleet_id` and `lane_type = 'chat'`.
Each durable task attaches 1:1 onto its own lane (`id = task_id`, `lane_type = 'task'`, `fk_durable_tasks_lane`).
Deleting the fleet cascades to every lane through `fleet_id`.

Each lane carries `status`, `fencing_token`, `active_attempt_id`, `active_conn_id`, `head_checkpoint_id`, `ready_at`, `parent_lane_id`, `role_name`, `model_override`, and `workspace_mode`, running with `fillfactor = 70` for in-place Heap-Only Tuple (HOT) updates.
`required_tags` stays solely on `fleet.fleets` and is joined at claim time so runner tag edits apply immediately.

`fencing_token` rises once per assignment, and every mutation from a run (report, usage report, inbox fold, and checkpoint commit) checks both `fencing_token` and `active_attempt_id` ([assignment and the fence](data_flow.md#assignment-and-the-fence)).
The scheduler indexes ready rows through the partial index `idx_lanes_ready_schedule ON exec.lanes (ready_at ASC, id ASC) WHERE ready_at IS NOT NULL` and claims disjoint rows across concurrent assigners with `FOR NO KEY UPDATE SKIP LOCKED`.

Warm sandbox affinity lives in `runner.parks` (`20261108123700_runner_parks.sql`, keyed by `lane_id`, `fillfactor = 70`), keeping runner affinity decoupled from the hot lane row.

### exec.subagent_roles and cross-turn subagents

Reusable custom subagent roles live in `exec.subagent_roles` (`20261207140000_exec_subagent_roles.sql`), scoped by `root_lane_id` with unique `(root_lane_id, name)` (duplicate names refuse with HTTP 409 `UZ-SUBAGENT-002`). Built-in types provide `research`, `coder`, and `verifier`.

- **Privilege intersection and caps.** Every `define_subagent` and `invoke_subagent` intersects requested tools, egress, secrets, and `model_override` against the parent's `ExecutionPolicy` (HTTP 403 `UZ-SUBAGENT-003`). Depth caps at `2` and concurrent open subagents cap at `8` (HTTP 400 `UZ-SUBAGENT-001`).
- **Workspace isolation.** `inherit` opens a read-only clone; `share` branches onto `agentsfleet/subagent/<child_id>` and carries its diff overlay to the waking parent via runner-mediated patch merge; `branch` keeps an independent branch and checkpoint lineage.
- **Transactional wakeup and recursive termination.** Child settlement, child `Ending::Waiting`, or child boot failure atomically inserts a fenced `subagent_msg` into the parent's `exec.inbox` while cancelling matching `thread.timers`. `manage_subagents(kill | kill_all)` runs a recursive Common Table Expression (CTE) under lane locks, cancelling descendants and emitting `Down::Cancel`. Child `billing.usage_events` roll up into the shared `TenantTranche` and owning durable task's `used_model_nanos`.

### exec.inbox and exec.messages

The daemon adds new messages to `exec.inbox` (`20261108125100_exec_inbox.sql`) without locking `fleet.fleets`.
It cancels matching `thread.timers` in the same transaction.

An idle lane gets a `ready_at` time. An active attempt receives `Down::InboxReady`.
The daemon also broadcasts `Subject::LaneReady`.

When the attempt finishes, one transaction moves the completed turn from `exec.inbox` to `exec.messages` (`20261108125105_exec_messages.sql`).
The turn keeps its `id` (`turn_id`). The read API uses stable identifiers for `/turns` and `/turns/{turn_id}/items/{item_id}`.

A history-only receipt, such as a model change, writes directly into `exec.messages` with no producer, so nothing runs it.
The change writes it on its own transaction (`afd_turns::view::activity::record_on`).
`afd_turns::view::activity::commit` commits that transaction, then tells open tails; a refused commit announces nothing.

Chat requests may store `images` beside `message` in `request_json`, and the retry digest includes them.
An image sent during a live run stays queued in `exec.inbox` for its own turn, so the model receives the complete message.

The columns that carry a design rule:

- **Order.** `sequence` orders a lane's turns across `exec.inbox` and `exec.messages`.
- **Retry key.** `producer`, `producer_key` and `payload_digest` are all set or all NULL; `UNIQUE (lane_id, producer, producer_key)` deduplicates matching digests and refuses mismatched `payload_digest` replays with HTTP 409.
- **Reply route.** `reply_provider` and `reply_address` are both set or both NULL, and intake freezes them.
- **Attempt stamps.** `run_fence` names the assignment that took the turn as its head, and `input_run_id` and `input_fence` name the attempt that folded it in.
- **Answer.** `tool_calls` is a summary, and `thread.items` holds the detail.

Foreign keys on `exec.inbox` and `exec.messages` reference `exec.lanes` and `identity.workspaces` with `ON DELETE CASCADE`, and `resumes_turn_id` is `ON DELETE SET NULL`.
`head_checkpoint_id` references `runner.checkpoints` via `lane_id`.
Durable-task continuations insert into `exec.inbox` inside the same flat settlement transaction (`exec.lanes` → `exec.inbox` → `exec.attempts`) with no `SAVEPOINT` subtransaction and without locking `fleet.fleets`.

`exec.inbox` triggers count each turn in `fleet.activity_counters.event_count` when it opens, and the 2-second billing settler (`billing.settle_usage_events`) updates `budget_used_nanos` and any uncounted `attempt_opened` events asynchronously.

The stored statuses are named in `af_core::turn::status`:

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

One row per armed timer, recurring cron, or internal liveness sweep (`20261207120000_thread_timers.sql`).
`timer_type` distinguishes user/agent timers (`one_shot`, `cron`) from internal system timers (`wait_recheck`, `lease_reaper`, `approval_sweep`, `head_refresh_retry`).

- **Single-fire authority.** `TimerDispatcher` claims due rows (`fire_at <= statement_timestamp()`) in batches of up to 64 with `FOR UPDATE SKIP LOCKED` on `idx_timers_due`, stamping `fired_at` (for one-shot or exhausted crons) or advancing `fire_at` to the next jittered future boundary atomically.
- **Atomic early-cancel.** `afd_turns`'s `admit_one.sql` CTE and `Turns::stage` stamp `cancelled_at` on matching `cancel_condition = 'any'` or `(cancel_condition = 'sender' AND cancel_sender_id = $sender_id)` rows in the same PostgreSQL transaction as turn intake, preventing post-cancel fires.
- **Transactional ownership.** Cron timers reference `fleet.schedules (id) ON DELETE CASCADE`, and task-scoped non-daemon (`daemon = false`) timers cancel automatically when their owning durable task finishes. Cluster-wide system timers deduplicate through a unique partial index on `(timer_type) WHERE workspace_id IS NULL AND cancelled_at IS NULL AND fired_at IS NULL`.

### exec.attempts

One row per try at a lane's head turn (`20261108123210_exec_attempts.sql`), with statuses `active`, `reported`, `expired` and `stopped`.
An attempt copies its scope and its turn's intake time, so billing and history read without a join.
`active_conn_id` links an active attempt to its host's `runner.connections` lease, so steady-state heartbeats update only `runner.connections.lease_expires_at` and issue zero mid-run updates on `exec.attempts`.
`cancel_requested_at` is the durable Stop mark, and `billed_at` records bounded runtime settlement when an attempt finishes or is bulk-reaped on connection expiry.

`runner_id` and `active_conn_id` are the foreign keys (`ON DELETE SET NULL`).
A settled attempt is history that outlives its fleet, turn and task, so those ids are held without a foreign key.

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

One row per answer owed to one destination (`20261108122700_thread_deliveries.sql`).
A lane is one `(provider, workspace_id)` pair, ordered by `sequence`; Slack is the only provider.
A claim writes a fresh `receipt`, and every later write matches it, so a lapsed holder's late write changes nothing ([outbound deliveries](data_flow.md#outbound-deliveries)).

`fleet_id` cascades from the fleet, and `UNIQUE (fleet_id, turn_id)` allows one delivery per turn.
`turn_id` has no foreign key, because a Slack notice owes a delivery with no turn behind it.

### thread.compactions and thread.replay_receipts

`thread.compactions` holds one fleet's private working summary, one row per thread.
Only a context compaction writes it, fenced by the run, and it cascades from the thread.

`thread.replay_receipts` holds every retry key, keyed `(scope, operation_id)`.
It is append-only and has no foreign keys, so a key outlives what it created.
`runner.history` records runner events, not conversations, so it stays in the `runner` schema.

## Limits

- Two turn references carry no foreign key; [Postgres schemas](postgres_schemas.md#limits) lists them.
- `exec.attempts` names no fleet or turn by foreign key, so a fleet purge deletes its active attempts in its own statement.
- Nothing deletes `runner.history` rows or settled runs; no retention policy exists.
- `durable_task_activity` has no length cap in the schema.

## Related pages

- [Postgres schemas](postgres_schemas.md): every schema, the naming rules and the deletion matrix.
- [Data flow](data_flow.md): how a turn moves from intake to answer.
- [Datastore scaling](datastore_scaling.md): why the turn rows are the queue.
- [Checkpoints](checkpoints.md): the checkpoint head on a turn.
