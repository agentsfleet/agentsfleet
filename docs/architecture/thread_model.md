---
type: explanation
audience: contributor
verified: 2026-12-09
product_version: 0.99.0
executable: false
---

# Thread model

Read this when you need the thread vocabulary, or the reason a thread table keeps or drops a foreign key.

## What it is

A conversation or task executes on an **execution lane** (`loops.threads`), and each input on it is a **turn** staged in the hot queue (`loops.inbox`) and archived on settlement into the append-only transcript (`loops.messages`).
Each try at answering a turn is an **attempt** (`loops.runs`), and each tool call an attempt makes is an **item** (`loops.items`).
Each answer owed to a chat destination is a **delivery** (`loops.deliveries`).

Execution tables and conversation records (`threads`, `runs`, `inbox`, `messages`, `items`, `deliveries`, `compactions`, `replay_receipts`, `timers`, `run_web_calls`, `subagent_roles`) all live in the `loops` Postgres schema, while runner liveness (`connections`, `parks`) lives in the `runner` schema.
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
Each durable task attaches 1:1 onto its own lane (`id = task_id`, `thread_type = 'task'`, `fk_durable_tasks_thread`).
Deleting the fleet cascades to every lane through `fleet_id`.

Each lane carries `status`, `fencing_token`, `active_run_id`, `active_connection_id`, `head_checkpoint_id`, `ready_at`, `parent_thread_id`, `role_name`, `model_override`, and `workspace_mode`, running with `fillfactor = 70` for in-place Heap-Only Tuple (HOT) updates.
`required_tags` stays solely on `fleet.fleets` and is joined at claim time so runner tag edits apply immediately.

`fencing_token` rises once per assignment, and every mutation from a run (report, usage report, inbox fold, and checkpoint commit) checks both `fencing_token` and `active_run_id` ([assignment and the fence](data_flow.md#assignment-and-the-fence)).
The scheduler indexes ready rows through the partial index `idx_threads_ready_schedule ON loops.threads (ready_at ASC, id ASC) WHERE ready_at IS NOT NULL` and claims disjoint rows across concurrent assigners with `FOR NO KEY UPDATE SKIP LOCKED`.

Warm sandbox affinity lives in `runner.parks` (`20261108123700_runner_parks.sql`, keyed by `thread_id`, `fillfactor = 70`), keeping runner affinity decoupled from the hot lane row.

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

The columns that carry a design rule:

- **Order.** `sequence` orders a lane's turns across `loops.inbox` and `loops.messages`.
- **Retry key.** `producer`, `producer_key` and `payload_digest` are all set or all NULL; `UNIQUE (thread_id, producer, producer_key)` deduplicates matching digests and refuses mismatched `payload_digest` replays with HTTP 409.
- **Reply route.** `reply_provider` and `reply_address` are both set or both NULL, and intake freezes them.
- **Attempt stamps.** `run_fence` names the assignment that took the turn as its head, and `input_run_id` and `input_fence` name the attempt that folded it in.
- **Answer.** `tool_calls` is a summary, and `loops.items` holds the detail.

Foreign keys on `loops.inbox` and `loops.messages` reference `loops.threads` and `identity.workspaces` with `ON DELETE CASCADE`, and `resumes_turn_id` is `ON DELETE SET NULL`.
`head_checkpoint_id` references `runner.checkpoints` via `thread_id`.
Durable-task continuations insert into `loops.inbox` inside the same flat settlement transaction (`loops.threads` → `loops.inbox` → `loops.runs`) with no `SAVEPOINT` subtransaction and without locking `fleet.fleets`.

`loops.inbox` triggers count each turn in `fleet.activity_counters.event_count` when it opens, and the synchronous `billing.usage_events_settle()` statement trigger updates `billing.usage_daily`, `fleet.activity_counters.budget_used_nanos`, and `billing.wallets` in the same transaction.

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
| `sleeping` | The run yielded on an armed `loops.timers` sleep and released its runner slot until fire or early-cancel |
| `cancelled` | A person pressed Stop |

### loops.timers

One row per armed timer, recurring cron, or internal liveness sweep (`20261207120000_loops_timers.sql`).
`timer_type` distinguishes user/agent timers (`one_shot`, `cron`) from internal system timers (`wait_recheck`, `expiry_reaper`, `approval_sweep`, `head_refresh_retry`).

- **Single-fire authority.** `TimerDispatcher` claims due rows (`fire_at <= statement_timestamp()`) in batches of up to 64 with `FOR UPDATE SKIP LOCKED` on `idx_timers_due`, stamping `fired_at` (for one-shot or exhausted crons) or advancing `fire_at` to the next jittered future boundary atomically.
- **Atomic early-cancel.** `afd_turns`'s `admit_one.sql` CTE and `Turns::stage` stamp `cancelled_at` on matching `cancel_condition = 'any'` or `(cancel_condition = 'sender' AND cancel_sender_id = $sender_id)` rows in the same PostgreSQL transaction as turn intake, preventing post-cancel fires.
- **Transactional ownership.** Cron timers reference `fleet.schedules (id) ON DELETE CASCADE`, and task-scoped non-daemon (`daemon = false`) timers cancel automatically when their owning durable task finishes. Cluster-wide system timers deduplicate through a unique partial index on `(timer_type) WHERE workspace_id IS NULL AND cancelled_at IS NULL AND fired_at IS NULL`.

### loops.runs

One row per try at a thread's head turn (`20261108123210_loops_runs.sql`), with statuses `active`, `reported`, `expired` and `stopped`.
An attempt copies its scope and its turn's intake time, so billing and history read without a join.
`active_connection_id` links an active attempt to its host's `runner.connections` heartbeat, so steady-state heartbeats update only `runner.connections.heartbeat_expires_at` and issue zero mid-run updates on `loops.runs`.
`cancel_requested_at` is the durable Stop mark, and `billed_at` records bounded runtime settlement when an attempt finishes or is bulk-reaped on connection expiry.

`runner_id` and `active_connection_id` are the foreign keys (`ON DELETE SET NULL`).
A settled attempt is history that outlives its fleet, turn and task, so those ids are held without a foreign key.

### loops.items

One row per tool call a run made, written when the call finishes (`20261108125110_loops_items.sql`).
`kind` is `tool_call` or `edit`, and `status` is `succeeded` or `failed` (`af_wire::tool_detail::item`).
For an edit, `changes` holds `[{path, added, removed}]`.

`fleet_id` and `turn_id` cascade from the fleet and the turn, and `run_id` is `ON DELETE SET NULL`, so an item outlives its run row.
`fencing_token` then finds the run's head turn, and `UNIQUE (run_id, sequence)` makes a retried post write each item once.

### loops.deliveries

One row per answer owed to one destination (`20261108122700_loops_deliveries.sql`).
A lane is one `(provider, workspace_id)` pair, ordered by `sequence`; Slack is the only provider.
A claim writes a fresh `receipt`, and every later write matches it, so a lapsed holder's late write changes nothing ([outbound deliveries](data_flow.md#outbound-deliveries)).

`fleet_id` cascades from the fleet, and `UNIQUE (fleet_id, turn_id)` allows one delivery per turn.
`turn_id` has no foreign key, because a Slack notice owes a delivery with no turn behind it.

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

- [Postgres schemas](postgres_schemas.md): every schema, the naming rules and the deletion matrix.
- [Data flow](data_flow.md): how a turn moves from intake to answer.
- [Datastore scaling](datastore_scaling.md): why the turn rows are the queue.
- [Checkpoints](checkpoints.md): the checkpoint head on a turn.
