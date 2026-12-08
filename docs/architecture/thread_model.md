---
type: explanation
audience: contributor
verified: 2026-12-08
product_version: 0.99.0
executable: false
---

# Thread model

Read this when you need the thread vocabulary, or the reason a thread table keeps or drops a foreign key.

## What it is

A conversation is a **thread**, and each input on it is a **turn**.
Each try at answering a turn is a **run**, and each tool call a run makes is an **item**.
Each answer owed to a chat destination is a **delivery**.

These nouns are tables in the `thread` Postgres schema.
This page holds their vocabulary and their key design.
Every column is declared in its file under `rustd/crates/daemon/afd_db/schema/`, so this page names only the columns that carry a design rule.

## Why it exists

One fleet has one conversation, and every part of it needs one home.
Each `thread.threads` row (one for chat, one per active task) serializes its queue, holding at most one active run at once.
The turn rows are the work queue, so accepted work survives any process or bus loss.

Naming, timestamp and identifier rules live in [Postgres schemas](postgres_schemas.md) and the SQL standard.

## How it behaves

### thread.threads

One chat row per fleet is written when the fleet is created (`20261108123650_thread_threads.sql`).
Its `id` equals `fleet_id`, and each durable task that runs gets its own row with `id` equal to the task's id.
Deleting the fleet cascades to every row through `fleet_id`.

Each row carries its fence, live run lease, and sticky runner.
Only the fleet's chat row (`id = fleet_id`) holds a sandbox park (`park_expires_at`).

`fencing_token` rises once per assignment, and every write from a run must match it ([assignment and the fence](data_flow.md#assignment-and-the-fence)).
A new thread starts with its lease already lapsed, and `last_runner_id` is `ON DELETE SET NULL`.

An assignment claims the row with one conditional upsert (`afd_fleet`'s `run/sql/shared/assign_thread.sql`).
It raises the fence only when no live run or other runner's park blocks it.

### thread.turns

One row per input on a thread (`20261108125100_thread_turns.sql`).
Intake writes a turn `queued`. The assignment that first runs it stamps its fence and sets `opened_at`, and the report settles it by setting `settled_at`.

A history-only receipt, such as a model change, is written opened and settled with no producer, so nothing runs it.
The change writes it on its own transaction (`afd_turns::view::activity::record_on`).
`afd_turns::view::activity::commit` commits that transaction, then tells open tails; a refused commit announces nothing.

Chat requests may store `images` beside `message` in `request_json`, and the retry digest includes them.
An image sent during a live run stays queued for its own turn, so the model receives the complete message.

The columns that carry a design rule:

- **Order.** `sequence` orders a thread's turns, and `UNIQUE (thread_id, sequence)` holds it.
- **Retry key.** `producer`, `producer_key` and `payload_digest` are all set or all NULL, and `UNIQUE (producer, producer_key)` stops a duplicate.
- **Reply route.** `reply_provider` and `reply_address` are both set or both NULL, and intake freezes them.
- **Run stamps.** `run_fence` names the assignment that took the turn as its head, and `input_run_id` and `input_fence` name the run that folded it in.
- **Answer.** `tool_calls` is a summary, and `thread.items` holds the detail.

Foreign keys go to `thread.threads` and `identity.workspaces` with `ON DELETE CASCADE`, and `resumes_turn_id` is `ON DELETE SET NULL`.
`fk_turns_durable_task_id_scope` points at `fleet.durable_tasks` by `(id, fleet_id, workspace_id)`.
`fk_turns_head_checkpoint` is added by `ALTER` in the checkpoint table's file, because the two tables point at each other.

Two triggers count a turn in `fleet.activity_counters` once, when it opens.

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
`timer_type` distinguishes user/agent timers (`one_shot`, `cron`) from internal system timers (`wait_recheck`, `lease_reaper`, `expired_task_sweep`, `approval_sweep`, `head_refresh_retry`).

- **Single-fire authority.** `TimerDispatcher` claims due rows (`fire_at <= statement_timestamp()`) in batches of up to 64 with `FOR UPDATE SKIP LOCKED` on `idx_timers_due`, stamping `fired_at` (for one-shot or exhausted crons) or advancing `fire_at` to the next jittered future boundary atomically.
- **Atomic early-cancel.** `afd_turns`'s `admit_one.sql` CTE and `Turns::stage` stamp `cancelled_at` on matching `cancel_condition = 'any'` or `(cancel_condition = 'sender' AND cancel_sender_id = $sender_id)` rows in the same PostgreSQL transaction as turn intake, preventing post-cancel fires.
- **Transactional ownership.** Cron timers reference `fleet.schedules (id) ON DELETE CASCADE`, and task-scoped non-daemon (`daemon = false`) timers cancel automatically when their owning durable task finishes. Cluster-wide system timers deduplicate through a unique partial index on `(timer_type) WHERE workspace_id IS NULL AND cancelled_at IS NULL AND fired_at IS NULL`.

### thread.runs

One row per try at a turn (`20261108123200_thread_runs.sql`), with the statuses `active`, `reported`, `expired` and `stopped`.
A run copies its scope and its turn's intake time, so billing and history read without a join.
`cancel_requested_at` is the durable Stop mark, and `last_metered_at` is the metering cursor, which never passes `run_expires_at`.

`runner_id` is the only foreign key.
A settled run is history that outlives its fleet, turn and task, so those ids are held without a foreign key.

### thread.items

One row per tool call a run made, written when the call finishes (`20261108125110_thread_items.sql`).
`kind` is `tool_call` or `edit`, and `status` is `succeeded` or `failed` (`af_wire::tool_detail::item`).
For an edit, `changes` holds `[{path, added, removed}]`.

`fleet_id` and `turn_id` cascade from the fleet and the turn, and `run_id` is `ON DELETE SET NULL`, so an item outlives its run row.
`fencing_token` then finds the run's head turn, and `UNIQUE (run_id, sequence)` makes a retried post write each item once.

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
- `thread.runs` names no fleet or turn by foreign key, so a fleet purge deletes its active runs in its own statement.
- Nothing deletes `runner.history` rows or settled runs; no retention policy exists.
- `durable_task_activity` has no length cap in the schema.

## Related pages

- [Postgres schemas](postgres_schemas.md): every schema, the naming rules and the deletion matrix.
- [Data flow](data_flow.md): how a turn moves from intake to answer.
- [Datastore scaling](datastore_scaling.md): why the turn rows are the queue.
- [Checkpoints](checkpoints.md): the checkpoint head on a turn.
