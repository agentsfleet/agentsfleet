# T — THREAD review: chat messages, turns, items, runs

Repository `agentsfleet` at `3878295b4` (main). Every count below is static, read from source; nothing was run, no database was queried.

Legend. RT = round trip: one statement, one `BEGIN` or one `COMMIT` (sqlx sends each alone). HOT = heap-only tuple update (Postgres writes no index entry). FK = foreign key. PK = primary key. CTE = common table expression. N = earlier finished turns on the history page (at most 100). K = model calls in the run.

Path shorthand: `fleet/` = `rustd/crates/daemon/afd_fleet/src/`, `turns/` = `rustd/crates/daemon/afd_turns/src/`, `schema/` = `rustd/crates/daemon/afd_db/schema/`, `daemon/` = `rustd/crates/daemon/`, `runner/` = `rustd/crates/runner/`.

Sources that are not my own reading: two subagents traced the runner-side cadence and the turn-checkpoint save. I re-opened the lines I rely on (`guard.rs:53-107`, `allocation.rs:12-110`, `settle.rs:28,83-94`, `conversation.rs:17-21`, `preflight/runtime.rs:111`, `runner_checkpoints.sql:94-96`); the rest of their line numbers are marked "(subagent)".

## 1. Answer first

- Structural first (TS1-TS6): one authority row in place of the thread/run pair that 35 statement files join (TS1); the recovery head off `thread.turns` (TS2); a lease row that holds only the lease (TS3); `runner.history` stops restating runs (TS4); durable-task payload off the turn (TS5).
- Statement trims: one plain chat message costs `38 + N + K` RT today and 19 after T1-T8 (`18 + K` without T4). Example N = 30, K = 4: 72 → 19.
- T1, −12 RT per run: the turn-checkpoint resume sends 10 statements plus `BEGIN`/`COMMIT` to learn "no checkpoint", while the feature is off in both deploy configs.
- T2, −(N − 1) RT per message: tool calls are read once per earlier turn, each on its own pool checkout.
- T3 −4 (tool-record post), T4 −(K − 1) (fold asks), T5 −2 (report), T6 −1, T7 −1, T8 −1.
- T9, −9 RT per web search or extract call (17 → 8).
- T10: every renewal (10 s) writes 6 index entries per live run on `thread.runs`; 0 after.
- T12: a turn-checkpoint save is 45 statements / 49 RT with 12 lone clock reads; 23 / 27 after. Off by default today.
- UUIDv7: every id column is `uuid`. Two statements mint turn ids in Postgres (`uuidv7()`), one casts a run id out of JSON, and ids sit in TEXT or JSON in `producer_key`, `actor`, `replay_receipts.scope`, `threads.resume_context` and `runner.history.metadata`. No CHECK enforces version 7, by rule SQL-ID.
- FK: 15 declared, all valid. `thread.threads` stores the fleet id twice; one FK closes a cycle through `thread.turns` by `ALTER` (TS2 removes it).

## 2. UUIDv7 adherence table

Minting path: `Entropy::uuid7` → `Uuid7::encode` → `uuid::Builder::from_unix_timestamp_millis` (`rustd/crates/foundation/af_crypto/src/entropy.rs:124-126`, `rustd/crates/foundation/af_core/src/id.rs:155-161`).

| table.column | type | minted by | v7? | TEXT id or cast? | verdict |
|---|---|---|---|---|---|
| `thread.threads.id` (`schema/20261108123650_thread_threads.sql:7`) | uuid | copy of the fleet id: `daemon/afd_fleet_lifecycle/src/creation/sql/insert.sql:16-22`, `fleet/run/sql/run/assign_turn_head.sql:24`, `fleet/run/sql/shared/assign_thread.sql:15` | as the fleet id | no | adheres; duplicate of `fleet_id` (T11) |
| `thread.threads.fleet_id` (:8) | uuid | fleet id (fleet reviewer) | as above | no | adheres |
| `thread.threads.last_runner_id` (:9) | uuid | reference | n/a | no | adheres |
| `thread.threads.resume_context` (:13) | JSONB | `{last_turn_id, last_response}` built at `fleet/run/finalize.rs:49-55`, written at `fleet/run/sql/commit_report.sql:212` and `apply_report_notice.sql:10` | n/a | **turn id in JSON**, beside a copy of the answer text | flag: a typed `last_turn_id` column replaces it (TS3) |
| `thread.turns.id` (`schema/20261108125100_thread_turns.sql:9`) | uuid | `turns/admit.rs:98`, `:138` (`self.entropy.uuid7(now)`) | yes | no | adheres on the intake path |
| `thread.turns.id`, activity rows | uuid | **Postgres**: `turns/view/sql/insert_turn.sql:6` `COALESCE($2, uuidv7())`, `$2` bound `None` at `turns/view/activity.rs:110`; `turns/view/sql/insert_access_activity.sql:9` `uuidv7()` | version 7, but not `af_core::id` | no | **does not adhere** to SQL-ID (`.orly/standards/domains/sql.md:186-196`): T13 |
| `thread.turns.thread_id`, `workspace_id`, `resumes_turn_id`, `input_run_id`, `durable_task_id`, `head_checkpoint_id` (:12, :13, :32, :36, :48, :57) | uuid | references | n/a | no | adheres |
| `thread.turns.producer_key` (:20) | TEXT | `<fleet_id>:<operation_id>` (`turns/view/steer/intake.rs:11-13`); the row's own id as text (`turns/admit.rs:104-107`); `<sender turn id>:<32 hex>` (`intake.rs:54-58`) | n/a | **ids in TEXT**, parsed back to `Uuid7` at `fleet/run/history_assignment.rs:193-195` | tolerated as a retry key; the parse-back is the defect (T14) |
| `thread.turns.actor` (:15) | TEXT | `fleet:<fleet_id>` (`turns/view/steer/fleet.rs:30-32`) | n/a | **id in TEXT** | tolerated (SQL-ACTOR names `actor TEXT`); flag only |
| `thread.turns.request_json` | JSONB | holds `durable_task_id`, compared as text at `turns/view/sql/latest_save_notice.sql:11` | n/a | **id in JSON** | flag (T14) |
| `thread.items.id` (`schema/20261108125110_thread_items.sql:18`) | uuid | daemon: `fleet/run/tool_detail/store.rs:73`; runner: `runner/afr_supervisor/src/client/run_verbs/mod.rs:260-262`, refused unless UUIDv7 at `daemon/afd_api_runner/src/handler/runner/effect.rs:47-50` | yes | no | adheres |
| `thread.items.workspace_id`, `fleet_id`, `run_id`, `turn_id` (:19-22) | uuid | references / scope copies | n/a | no | adheres |
| `thread.items.effect_key` (:34) | TEXT | sha256 of turn, tool, call (`fleet/run/effect/mod.rs:117-120`) | n/a | digest | adheres |
| `thread.runs.id` (`schema/20261108123200_thread_runs.sql:9`) | uuid | `fleet/run/issue/mod.rs:183-187` | yes | no | adheres |
| `thread.runs.runner_id`, `fleet_id`, `workspace_id`, `tenant_id`, `turn_id`, `durable_task_id` (:10-15, :31) | uuid | references / scope copies | n/a | no | adheres |
| `thread.compactions.id` (`schema/20261108123655_thread_compactions.sql:6`) | uuid | `fleet/run/context.rs:118`; `:84` mints one that a read never uses | yes | no | adheres; the key is surplus (T8) |
| `thread.compactions.thread_id` (:7) | uuid | reference | n/a | no | adheres |
| `thread.deliveries.id`, `receipt` (`schema/20261108122700_thread_deliveries.sql:6`, :14) | uuid | `fleet/run/commit/mod.rs:184-191`; a re-claim's receipt at `daemon/afd_outbound/src/worker/mod.rs:180` | yes | no | adheres |
| `thread.deliveries.fleet_id`, `workspace_id`, `turn_id` (:8, :12) | uuid | references | n/a | no | adheres |
| `thread.replay_receipts.scope` (`schema/20261122090800_thread_replay_receipts.sql:10`) | TEXT | `<workspace>:turn:<turn>:checkpoint`, `<workspace>:fleet:create:<person>` (:3) | n/a | **ids in TEXT** | the shape SQL-RETRYKEY prescribes (`sql.md:145-150`); leave |
| `thread.replay_receipts.operation_id` (:11) | uuid | the caller (the runner's Begin; the client on fleet create) | unverified: reading the runner's Begin constructor and the create handler settles it | no | adheres in type |
| `thread.replay_receipts.resource_id` (:13) | uuid | `fleet/run/turn_checkpoint/allocation.rs:88` | yes | no | adheres |
| `thread.run_web_calls.run_id` (`schema/20261127164600_thread_run_web_calls.sql:14`) | uuid | reference; the table has no `id`, natural key (:24) | n/a | no | adheres (SQL-ID's natural-key exception) |
| `thread.run_web_calls.effect_key` | TEXT | digest (`fleet/run/web/receipt.rs:30-32`) | n/a | digest | adheres |
| `fleet.activity_counters.fleet_id` (`schema/20261108123000_fleet_activity_counters.sql:5`) | uuid PK | the parent's id | n/a | no | adheres (keyed by its parent) |
| `runner.history.id` (`schema/20261108123400_runner_history.sql:4`) | uuid | `fleet/run/issue/mod.rs:183-187`, `fleet/run/commit/mod.rs:184-191`, `daemon/afd_runner/src/silence.rs:79,148`, `daemon/afd_runner/src/heartbeat/mod.rs:240` | yes | no | adheres. unverified: the registration row's id (`insert_runner_with_history.sql:15`, `$13`); reading `daemon/afd_runner/src/register.rs` settles it |
| `runner.history.metadata` (:7) | JSONB | run, fleet and turn ids as text (`fleet/run/sql/run/row.rs:101-106`, `fleet/run/commit/mod.rs:231-235`) | n/a | **ids in JSON** | flag (T14) |

Grep results (statement and Rust files under `rustd/crates`, tests set aside):

- `gen_random_uuid`, `uuid_generate`, `new_v4`, `now_v7`: none in product code. One test: `daemon/afd_db/tests/integration_uuid_text.rs:39`.
- `uuidv7()` in product statements: the two above. The syntax `RETURNING WITH (OLD AS prior)` (`assign_turn_head.sql:88`) and `uuidv7()` both imply Postgres 18 (inferred, not checked against the compose file).
- Id cast between text and uuid: one, `fleet/run/sql/history/select_access_asking_turn.sql:8` `(g.evidence->>'run_id')::uuid`.
- `$n::uuid` annotations on parameters (`assign_thread.sql:10,15`, `select_ledger_candidates.sql:55`, `commit_report.sql:133`, `select_access_call.sql:13-14`, `census.sql:14`, `claim_heads.sql:5`, `next_lapse.sql:16`): type annotations on values bound as `Uuid7`, no conversion. unverified per call site that the bind is `Uuid7` and not `&str`; the `.bind(` beside each settles it.
- `commit_report.sql:174` `split_part(c.data ->> 'call_id', ':', 2)::bigint` parses a `{fence}:{n}` call address, not an identifier.
- CHECK on version 7: none (`grep -rn "uuid_extract_version\|uuidv7" schema/` is empty). That is by rule: SQL-ID forbids a version CHECK (`sql.md:194-195`).

## 3. FK validity table

| constraint | columns → referenced | on delete | valid? | issue |
|---|---|---|---|---|
| inline, unnamed (`thread_threads.sql:8`) | `threads.fleet_id` → `fleet.fleets(id)` | CASCADE | yes | redundant with `id`: `CHECK (id = fleet_id)` (:16) makes two keys for one value; `idx_threads_fleet_id` (:21) is a non-unique twin of the PK (T11) |
| inline, unnamed (:9) | `threads.last_runner_id` → `runner.runners(id)` | SET NULL | yes | indexed twice (:23-24 partial, :28 full) |
| `fk_turns_thread_id` (`thread_turns.sql:61-62`) | `turns.thread_id` → `thread.threads(id)` | CASCADE | yes | indexed (leading column of five indexes) |
| `fk_turns_workspace_id` (:63-64) | `turns.workspace_id` → `identity.workspaces(id)` | CASCADE | yes | second cascade path beside fleet → thread → turn; costs one extra check per insert, in-statement |
| `fk_turns_resumes_turn_id` (:65-66) | `turns.resumes_turn_id` → `thread.turns(id)` | SET NULL | yes | partial index serves it |
| `fk_turns_durable_task_id_scope` (:67-68) | `(durable_task_id, thread_id, workspace_id)` → `fleet.durable_tasks(id, fleet_id, workspace_id)` | SET NULL (`durable_task_id`) | yes | partial index leads with `durable_task_id` (:113-115) |
| `fk_turns_head_checkpoint` (`schema/20261122090200_runner_checkpoints.sql:94-96`) | `(head_checkpoint_id, id)` → `runner.checkpoints(id, turn_id)` | SET NULL (`head_checkpoint_id`), DEFERRABLE INITIALLY DEFERRED | yes | no index on `head_checkpoint_id`, correctly: the pair names the turn's `id`, so the PK finds the row (`thread_turns.sql:108-109`) |
| `fk_items_run_id` (`thread_items.sql:40-41`) | `items.run_id` → `thread.runs(id)` | SET NULL | yes | `uq_items_run_id_sequence` leads with `run_id`; the NULL arm is read at `turns/view/history/select_tool_call.sql:16-24` and proved by `daemon/afd_fleet/tests/integration_item_retention.rs` |
| `fk_items_turn_id` (:43-44) | `items.turn_id` → `thread.turns(id)` | CASCADE | yes | `idx_items_turn_id` (:51) |
| inline, unnamed (`thread_runs.sql:10`) | `runs.runner_id` → `runner.runners(id)` | SET NULL | yes | indexed (:50-54) |
| inline, unnamed (`thread_compactions.sql:7`) | `compactions.thread_id` → `thread.threads(id)` | CASCADE | yes | unique index (:14-15) beside a surrogate PK: two keys (T8) |
| inline, unnamed (`thread_deliveries.sql:8`) | `deliveries.fleet_id` → `fleet.fleets(id)` | CASCADE | yes | `uq_deliveries_fleet_id_turn_id` leads with `fleet_id` (:21) |
| inline, unnamed (`thread_run_web_calls.sql:14`) | `run_web_calls.run_id` → `thread.runs(id)` | CASCADE | yes | PK leads with `run_id` (:24) |
| inline, unnamed (`fleet_activity_counters.sql:5`) | `activity_counters.fleet_id` → `fleet.fleets(id)` | CASCADE | yes | is the PK |
| inline, unnamed (`runner_history.sql:5`) | `history.runner_id` → `runner.runners(id)` | CASCADE | yes | question, not defect: an append-only audit table loses a deleted runner's rows, while `thread.runs` keeps them (SET NULL). The slot says "kept until a retention policy is chosen" (:1) |

Foreign keys that are absent:

| column | status |
|---|---|
| `thread.runs.fleet_id`, `workspace_id`, `tenant_id`, `turn_id` (`thread_runs.sql:11-15`) | absent by design, stated in the slot (:3-5): a settled run is history that outlives its fleet. Valid. |
| `thread.items.fleet_id`, `workspace_id` (`thread_items.sql:19-20`) | absent by design, stated (:3-6). Valid. |
| `thread.replay_receipts` (all) | absent by rule SQL-RETRYKEY. Valid. |
| `thread.turns.input_run_id` (`thread_turns.sql:36`) | absent and unstated. Safe by invariant: a run is deleted only when no runner heard of it (`fleet/run/unsent/release.sql:9-13`) or with its fleet (`daemon/afd_fleet_lifecycle/src/purge.rs:90-102`). Leave; add one comment line to the slot. |
| `thread.deliveries.turn_id` (`thread_deliveries.sql:12`) | absent and unstated. Safe: delivery and turn both die with the fleet. Leave; add one comment line. |
| `thread.runs.durable_task_id` (`thread_runs.sql:31`) | absent; consistent with the slot's history rule. Leave. |

Naming: seven constraints are named `fk_*` and eight are inline and unnamed. SQL-FKSTATE (`sql.md:295`) matches a refusal by constraint name, so an unnamed one cannot be matched without Postgres's generated name.

## 4. Normalization verdict per table

| table | verdict | why, with the statement it saves or costs |
|---|---|---|
| `thread.threads` | normalize | One value in two columns with a CHECK and a spare index; a JSON copy of the last answer on the row renewal rewrites; a deadline and a holder that `thread.runs` also stores. Key it by `fleet_id` (T11), move the context off it (TS3), and consider one authority row (TS1). |
| `thread.turns` | normalize two concerns out, keep the rest | The queue entry and the event stay in one row, which is why intake is one statement and every viewer page is one statement. The recovery head (TS2) and the durable-task payload (TS5) leave: 34 columns → 28, 12 keys and indexes → 11, 4 CHECKs and 1 trigger fewer, and a 162-line slot comes back toward the 100 lines rule SQL-SLOT allows (`.orly/standards/domains/sql.md:24`). `tool_calls JSONB` stays: a display summary of `thread.items` that saves one item read per turn on every page. |
| `thread.items` | leave | `fleet_id` and `workspace_id` are scope copies (SQL-ONEFACT's named exception) and save a join in all six item reads. |
| `thread.runs` | leave the columns, fix two indexes | Scope copies are deliberate (history outlives the fleet). The index set makes every renewal a full index rewrite (T10). |
| `thread.compactions` | normalize the key, keep the table | One row per thread: key it by `thread_id` (SQL-ID exception). Saves one index, one wasted id per load, and with a join one RT per run (T8). |
| `thread.deliveries` | leave | `answer`, `destination` and `workspace_id` are a delivery snapshot (named exception). The row is written inside the report statement, 0 RT. |
| `thread.replay_receipts` | leave | The standard's own shape. |
| `thread.run_web_calls` | leave | Natural key; the cost is in the proof statements around it (T9). |
| `fleet.activity_counters` | leave | A trigger-kept aggregate (named exception, `thread_turns.sql:124-148`); it saves a count on every assignment. `commit_report.sql:279-282` reads it twice in one statement. |
| `runner.history` | normalize | Each chat message adds 2 rows and 6 index entries (issue audit `insert_run_with_turn.sql:77-82`, report audit `commit_report.sql:234-237`; indexes `runner_history.sql:12-19`), in-statement, 0 RT. They restate `thread.runs` facts with ids as JSON text: read them from `thread.runs` (TS4). The page read is 6 RT and counts the whole table per page (T15). |

Findings with no statement count attached:

- `runner.history`'s trigger function is still named `runner.events_refuse_update` and raises `'events is append-only'` (`runner_history.sql:21-25`): a stale name.
- `interval '1 millisecond'` is spelled three times: `fleet/run/sql/commit_report.sql:211`, `fleet/run/unsent/release.sql:34`, `daemon/afd_fleet_lifecycle/src/creation/sql/insert.sql:19` (rule NSQ, a magic number).
- `fleet/run/sql/history/select_access_call.sql:18` has `SELECT * FROM records` (rule SQL-ROW) and the literal `'request_access'` (:11, :31).
- Stale pointers: `fleet/run/sql/tool_detail.rs:3` ("afd_db/schema/1710"), `fleet/run/sql/standing.rs:3` ("afd_db/schema/1810").
- `commit_report.sql` reads the usage cost twice (:268-275) and joins `fleet.fleets` three times (:43-47, :121, :298): 0 RT, fewer probes.
- The delivery worker spends 4 statements / 6 RT per delivered connector answer (`daemon/afd_outbound/src/delivery/mod.rs:161-211`, `outcome.rs:64-90`). Not proposed: unverified against the worker loop at `daemon/afd_outbound/src/lanes/mod.rs:288`.
- Viewer reads are already one statement each: thread page (`turns/view/history/mod.rs:181-212`), detail (:122-137), listing (:216-250), tool call (`turns/view/history/tool_call.rs:148-163`). The Server-Sent Events crate `afd_sse` holds no SQL (grep for `sqlx::` is empty); progress frames for a plain chat reach no table (`fleet/run/activity/mod.rs:171-200`).

## 5. Proposals

### Structural refactors (TS1-TS6)

These change table shape, not statement count alone. Nothing is in production, so each edits its schema slot in place. They come before the statement trims (T1-T15) because several trims fall out of them: TS2 contains T1's test and T12's index fix, TS3 contains the schema halves of T8 and T11, TS4 shrinks what T15 counts.

```
today                                                  after
fleet.fleets                                           fleet.fleets
 ├─ thread.threads   id = fleet_id (CHECK)              ├─ thread.threads   fleet_id PK: fence counter, live run, park
 │    lease + holder + deadline + last answer (JSON)    │    └─ thread.contexts  fleet_id PK: last turn, compaction
 │    └─ thread.compactions  id + UNIQUE(thread_id)     ├─ fleet.activity_counters  fleet_id PK
 ├─ fleet.activity_counters  fleet_id PK                └─ thread.turns  28 columns: ledger + event
 └─ thread.turns  34 columns: ledger + event                 ├─ runner.turn_heads         turn_id PK  (recovery head)
      + durable-task payload + recovery head                 ├─ fleet.durable_task_turns  turn_id PK  (plan, activity)
      └─ thread.items                                        └─ thread.items
thread.runs   holder + deadline again                  thread.runs   the only holder and deadline; the feed's run events
runner.history  runner events + 2 rows per message     runner.history  runner events only
```

### TS1. One authority row: the thread names its live run
Path and frequency: every runner verb, every renewal, every assignment and every report.
BEFORE  (`schema/20261108123650_thread_threads.sql:7-15`, `schema/20261108123200_thread_runs.sql:9-28`)
```
  thread.threads (fleet id, last_runner_id, fencing_token, run_expires_at, ...)                  the lease
  thread.runs    (id, runner_id, fleet_id, fencing_token, run_expires_at, status, ...)           the holder
  "this run holds its thread" is a six-term rule each statement spells out:
      r.fleet_id = s.fleet_id AND r.fencing_token = s.fencing_token AND r.runner_id = s.last_runner_id
      AND r.status = $active AND r.run_expires_at > clock AND s.run_expires_at > clock
  #  where                                                           count
  1  statement files naming both tables                              35 of the 51 that name thread.threads (grep, daemon/afd_*/src)
  2  statement files that write thread.threads                       12, creation and the test fixture aside
  3  per renewal, per run (renew_batch.sql:57-79, :121-132)          2 row locks · 2 row updates
  4  thread row writes per chat message                              assignment `won_thread`, issue `held`, report `released` = 3, plus 1 per renewal
  5  schema rule "a fleet has at most one live run"                  none; every statement re-proves it with the fence
  Σ  35 statement files carry the rule · 2 locks and 2 updates per live run per 10 s · the holder and the deadline are stored twice
```
AFTER
```
  thread.threads (fleet_id PK, fencing_token, live_run_id UUID REFERENCES thread.runs(id) ON DELETE SET NULL,
                  last_runner_id, park_expires_at, ...)              the counter, the pointer, the park
  thread.runs    unchanged: its run_expires_at is the only deadline, its runner_id the only holder
  "this run holds its thread" = s.live_run_id = r.id AND r.run_expires_at > clock          two primary-key probes
  #  where                                                           count
  1  proof statements                                                one shared text with lock variants, the way
                                                                     sql/standing.rs:29-51 already composes RUN_READ and RUN_JUDGED
  3  per renewal, per run                                            1 row lock · 1 row update; the thread row is not written
  4  thread row writes per chat message                              assignment and report = 2
  5  "at most one live run"                                          structural: one pointer
  Σ  1 proof text · 1 lock and 1 update per live run per 10 s · each fact stored once
```
ASCII flow:
```
before  verb ─► join runs ⋈ threads on fleet, fence, runner ─► compare two deadlines ─► act
after   verb ─► run by id ─► is it the thread's live run, and unexpired? ─► act
```
Bloat: a holder and a deadline kept equal in two rows by every writer (rule SQL-ONEFACT), and a comparison rule hand-written into 35 files, each a place for it to drift. The proofs T3, T8 and T9 trim are copies of this one rule.
Saving: 0 round trips by itself; −1 row lock and −1 row update per live run per renewal; one statement family to maintain instead of about a dozen variants (`live_run.sql`, `select_live_fence_by_fleet.sql`, `select_live_fence_by_run.sql`, `turns/context/holds.sql`, `web/sql/holds_thread.sql`, `web/sql/thread.sql`, `durable_task/sql/lock_thread.sql`, `turn_checkpoint/sql/lock_run.sql`, the `locked_thread` steps of `fenced_insert.sql`, `fenced_update.sql`, `renew_batch.sql`, `meter_run.sql`, `commit_report.sql`).
FK check: new `threads.live_run_id` → `thread.runs(id)` ON DELETE SET NULL (runs are deleted by `fleet/run/unsent/release.sql:27` and the fleet purge). It needs `UNIQUE (live_run_id) WHERE live_run_id IS NOT NULL` to serve that action, which makes the assignment's and the report's thread updates non-heap-only (2 per message). No cycle, since `thread.runs` holds no foreign key to the thread; the runs slot already precedes the threads slot, so no `ALTER`.
UUIDv7: `live_run_id` holds a run id minted at `fleet/run/issue/mod.rs:183-187`: adheres.
Why safe / risk: high; sign-off here is for a design spike, not the change. Two things reading did not settle. First, the gap: `assign_turn_head.sql` commits the lease, and `insert_run_with_turn.sql` inserts the run in a second transaction after the balance and grants reads (`fleet/run/pull/mod.rs:115-202`), with `release_runless_thread.sql` freeing a thread that issued none; a pointer needs the run row to exist when the thread is won, or a short assignment lease to remain. Second, the thread lock is what serializes a renewal against a reassignment today (`renew_batch.sql:57-68` locks threads first; `assign_turn_head.sql:14-18` skips a locked thread); taking it out of renewal means reassignment must lock the prior run before judging its deadline.
Test: every counted suite keeps its totals; `daemon/afd_fleet/tests/integration_renew_batch.rs:84-146` adds that one frame leaves `pg_stat_user_tables.n_tup_upd` for `thread.threads` unchanged, and `statements.rs` shows the frame still at 2 statements.
Sign-off: ☐ yes ☐ no

### TS2. The recovery head leaves `thread.turns`
Path and frequency: every turn-checkpoint save and resume; every assignment (one test); checkpoint maintenance.
BEFORE  (`schema/20261108125100_thread_turns.sql:54-58, :108-111`; `schema/20261122090200_runner_checkpoints.sql:94-96`)
```
  thread.turns.head_checkpoint_id, next_checkpoint_generation        2 columns and 1 CHECK on every turn, chat turns included
  idx_turns_id_recovering (id) WHERE next_checkpoint_generation IS NOT NULL
  fk_turns_head_checkpoint                                           added by ALTER TABLE in a later slot, deferred: it closes a cycle
                                                                     (runner.checkpoints.turn_id → thread.turns, runner_checkpoints.sql:6)
  #  statement file                              touches thread.turns            cost
  1  turn_checkpoint/sql/head_insert.sql         UPDATE, NULL → 1                10 index entries (the predicate column changes)
  2  turn_checkpoint/sql/head.sql                FOR NO KEY UPDATE               lock on the turn row
  3  turn_checkpoint/sql/head_allocate.sql       UPDATE, generation + 1          10 index entries, every save
  4  turn_checkpoint/sql/head_swap.sql           UPDATE head_checkpoint_id       heap-only when the page has room
  5  maintenance_head.sql, maintenance_candidates.sql (:2-7)                     page through the partial index
  6  run/sql/run/assign_turn_head.sql:76         a.head_checkpoint_id IS NULL    the assignment's resume gate
  Σ  7 statement files · 3 UPDATEs of a 34-column, 12-index row per save · 10 index entries or more per save (a chat turn sits in 10 of the 12) · 1 FK cycle closed by ALTER
```
AFTER
```
  runner.turn_heads (turn_id UUID PRIMARY KEY REFERENCES thread.turns(id) ON DELETE CASCADE,
                     head_checkpoint_id UUID, next_generation BIGINT NOT NULL CHECK (next_generation > 0),
                     created_at, updated_at,
                     FOREIGN KEY (head_checkpoint_id, turn_id) REFERENCES runner.checkpoints(id, turn_id)
                         ON DELETE SET NULL (head_checkpoint_id))    in a slot after runner.checkpoints: no ALTER, no cycle
  a turn that never checkpointed has no row
  #  statement                                   touches                         cost
  1  head_insert                                 INSERT ... ON CONFLICT DO NOTHING   1 index entry, once per turn
  2  head                                        primary-key read, FOR NO KEY UPDATE
  3  head_allocate, head_swap                    UPDATE of a 5-column row        heap-only: no indexed column changes
  5  maintenance                                 pages the table by its primary key
  6  assign_turn_head.sql                        NOT EXISTS / LEFT JOIN on turn_heads, one probe in the same statement
  Σ  7 statement files, same count · 0 writes to thread.turns per save · 0 index entries per save after the first · no ALTER
```
ASCII flow:
```
before  save ─► UPDATE thread.turns (12 indexes) ─► UPDATE thread.turns ─► UPDATE thread.turns
after   save ─► UPDATE runner.turn_heads (1 index, heap-only) × 2        thread.turns untouched
```
Bloat: private recovery state of the checkpoint subsystem on the busiest table in the area; a partial index whose predicate column changes on every save; the one foreign key in these tables that must be added by `ALTER` to close a cycle.
Saving: 0 round trips by itself; −10 index entries per save; `thread.turns` loses 2 columns, 1 index, 1 CHECK and its only cross-slot constraint. T1 becomes "no row, no resume".
FK check: `fk_turns_head_checkpoint` is replaced by an ordinary composite key on the new table (valid, same SET NULL); `runner.checkpoints.turn_id` → `thread.turns(id)` unchanged. unverified: whether the deferral is still needed once the cycle is gone; the checkpoint reviewer's delete order settles it.
UUIDv7: `turn_id` and `head_checkpoint_id` are references to ids minted at `turns/admit.rs:98` and `fleet/run/turn_checkpoint/allocation.rs:88`: adhere.
Why safe / risk: medium. The turn row lock (`lock_turn.sql:5`) stays the serializer between a save and a settlement, so the guard's order is unchanged; only the row that carries the head moves. The table belongs to the checkpoint reviewer; this is the thread side of the same change.
Test: the turn-checkpoint integration suites keep their cases; a counted save asserts `ran.calls_containing("UPDATE thread.turns") == 0`, and `afd_db`'s migration test shows no `ALTER TABLE thread.turns`.
Sign-off: ☐ yes ☐ no

### TS3. The lease row holds only the lease; per-fleet rows share one key
Path and frequency: the thread row is rewritten by every renewal (10 s), assignment and report.
BEFORE  (`schema/20261108123650_thread_threads.sql`, `schema/20261108123655_thread_compactions.sql`, `schema/20261108123000_fleet_activity_counters.sql`)
```
  three one-row-per-fleet tables, three key shapes:
    thread.threads            id PK + fleet_id FK + CHECK (id = fleet_id)
    thread.compactions        id PK + UNIQUE (thread_id)
    fleet.activity_counters   fleet_id PK
  thread.threads.resume_context JSONB = {last_turn_id, last_response} (fleet/run/finalize.rs:49-55):
    the last turn's id as JSON text and a copy of its answer, on the row every renewal copies
  #  statement                                                     touches
  1  commit_report.sql:207-219 `released`                          writes resume_context with the lease release
  2  apply_report_notice.sql:10                                    writes resume_context
  3  assign_turn_head.sql:109-112 `installed`                      reads it for the next run
  4  select_fleet_with_thread.sql:6                                reads it
  5  turns/context/*.sql (4 files)                                 thread.compactions by thread_id through a second unique index
  Σ  3 key shapes · 7 indexes across the three tables · 1 id in JSON · 1 answer stored twice
```
AFTER
```
  thread.threads   (fleet_id PK → fleet.fleets, last_runner_id, fencing_token, run_expires_at, park_expires_at,
                    created_at, updated_at)                        fixed-width lease row, 2 indexes (T11)
  thread.contexts  (fleet_id PK → thread.threads ON DELETE CASCADE,
                    last_turn_id UUID,           -- no foreign key, stated in the slot: both rows die with the fleet
                    document JSONB, resource_version BIGINT, created_at, updated_at)
                    replaces thread.compactions and takes the resume pointer
  the last answer is read from its turn (answer_text) by the assignment statement's own join
  #  statement                                                     touches
  1  commit_report.sql                                             sets last_turn_id in thread.contexts, same statement, +0 RT
  3  assign_turn_head.sql `installed`                              joins contexts → turns, same statement, +0 RT
  5  context load                                                  one statement (T8)
  Σ  1 key shape · 4 indexes · 0 ids in JSON · the answer stored once
```
ASCII flow:
```
before  renew every 10 s ─► new version of (lease + last answer JSON)
after   renew every 10 s ─► new version of a fixed-width lease row; context sits beside it, written once per report
```
Bloat: the answer text copied into the lease row at every report and re-copied by each renewal while it is small enough to stay inline; three ways to say "this fleet's row"; a surrogate key and a CHECK that exist only to keep two columns equal.
Saving: 0 round trips beyond T8's −1; −3 indexes; one key shape, so every per-fleet statement addresses its row the same way; the assignment reads a typed turn id instead of parsing JSON.
FK check: `threads.fleet_id` becomes the key (valid); new `contexts.fleet_id` → `thread.threads` CASCADE, served by its primary key; `fk_turns_thread_id` re-points to `thread.threads(fleet_id)`. `contexts.last_turn_id` carries no foreign key on purpose, like `thread.deliveries.turn_id`: a SET NULL key would need an index, or a fleet purge would scan `thread.contexts` once per deleted turn.
UUIDv7: `last_turn_id` becomes a `uuid` column bound as `Uuid7`; today it is text inside JSON: does not adhere before, adheres after.
Why safe / risk: medium. unverified: that `last_response` always equals the last turn's `answer_text`; `fleet/run/commit/mod.rs:194` passes `report.last_response`, and the notice path passes the notice (`commit/steps.rs:65`). If they can differ, `thread.contexts` keeps a `last_response` column and only the id is typed. unverified: the usual size of `resume_context`; `pg_column_size` on seeded rows settles how much each renewal copies.
Test: `integration_assignment_delivery.rs` and `integration_report_statement.rs` keep their statement totals (`ran.total()`), which proves the move added no round trip; `test_every_sql_file_prepares` covers the renamed statements.
Sign-off: ☐ yes ☐ no

### TS4. `runner.history` keeps runner events; a run's issue and settlement are read from `thread.runs`
Path and frequency: two rows per chat message today; the operator's history page.
BEFORE  (`fleet/run/sql/run/insert_run_with_turn.sql:77-82`, `fleet/run/sql/commit_report.sql:234-237`)
```
  #  statement                                    touches                              cost per chat message
  1  insert_run_with_turn.sql `audit`             INSERT runner.history                1 row · 3 index entries · 1 id minted (issue/mod.rs:183-187)
  2  commit_report.sql `audit`                    INSERT runner.history                1 row · 3 index entries · 1 id minted (commit/mod.rs:184-191)
     metadata JSONB = {run_id, fleet_id, turn_id} as text (row.rs:101-106, commit/mod.rs:231-235)
  3  runner_view/count_events.sql                 COUNT(*) of the runner's history     grows by 2 per message, no retention (runner_history.sql:1)
  the same facts already live in thread.runs: runner_id, created_at, status, updated_at, with
  idx_runs_runner_id_created_at_id (thread_runs.sql:50-51) and a slot that calls a settled run history (:3-7)
  Σ  2 rows · 6 index entries · 2 ids · 3 identifiers as JSON text per message
```
AFTER
```
  runner.history    registered, online, offline, drained, cordon lifted: the rows afd_runner writes
  thread.runs       + settled_at TIMESTAMPTZ(3), a NULL marker stamped by the report
  history page      one statement, two arms merged on (created_at, id): runner.history, and thread.runs
                    by runner (issued at created_at, settled at settled_at)
  Σ  0 rows · 0 index entries · 0 ids · 0 identifiers as JSON text per message
```
ASCII flow:
```
before  issue ─► thread.runs row + runner.history row      report ─► thread.runs update + runner.history row
after   issue ─► thread.runs row                           report ─► thread.runs update (settled_at)
        history page = runner events ∪ this runner's runs
```
Bloat: a second home for "this runner ran that run" (rule SQL-ONEFACT), with the identifiers flattened to text; a count that scans it.
Saving: 0 round trips; −2 row inserts, −6 index entries and −2 identifiers minted per chat message; the two `audit` steps and the three metadata keys disappear. `settled_at` also gives the schema a NULL marker for "live run", which the status text cannot give a partial index (rule STS).
FK check: `history.runner_id` → `runner.runners(id)` unchanged (valid). `thread.runs.runner_id` is SET NULL, so a deleted runner's runs leave its feed, as its history rows do today by CASCADE.
UUIDv7: removes two minted ids per message and three ids held as JSON text; the feed reads `thread.runs.id`, a `uuid`.
Why safe / risk: medium, and a product call: the feed's run events would be derived, so their event names and filters (`count_events.sql:3`) need a mapping, and the keyset cursor must order two sources. unverified: that no reader depends on a run row in `runner.history` other than the page; `grep -rn "meta::RUN_ID"` over `daemon/` settles it.
Test: `daemon/afd_runner/tests/integration_runner_plane/report_writes.rs` (already counted) asserts no `runner.history` insert on a report; the history page test asserts the merged order.
Sign-off: ☐ yes ☐ no

### TS5. Durable-task payload leaves the turn
Path and frequency: every turn row carries the columns; every thread page reads one of them; each durable-task progress batch rewrites one.
BEFORE  (`schema/20261108125100_thread_turns.sql:41-53, :75-79, :150-159`)
```
  on every turn, chat turns included:
    plan JSONB, plan_digest TEXT                                    + ck_turns_plan_both_or_neither + trg_turns_refuse_plan_change
    durable_task_activity JSONB NOT NULL DEFAULT jsonb_build_array() + ck_turns_durable_task_activity_array
    durable_task_activity_sequence BIGINT NOT NULL DEFAULT 0         + ck_turns_durable_task_activity_sequence_nonnegative
  #  statement                                              touches
  1  run/activity/durable_task_history.sql:4-39             locks thread, run and turn; rewrites the whole activity array on the turn row
  2  turns/view/history/statement/select_thread_page.sql:9  every thread page selects durable_task_activity
  Σ  4 columns · 3 CHECKs · 1 trigger · 2 DEFAULTs on the chat path's table · the slot is 162 lines against the 100 of rule SQL-SLOT
```
AFTER
```
  fleet.durable_task_turns (turn_id UUID PRIMARY KEY REFERENCES thread.turns(id) ON DELETE CASCADE,
                            plan JSONB, plan_digest TEXT, activity JSONB NOT NULL, activity_sequence BIGINT NOT NULL,
                            created_at, updated_at)                 one row per task turn, none for a chat turn
  thread.turns keeps durable_task_id and durable_task_generation: the assignment routes on them (assign_turn_head.sql:49-63)
  #  statement                                              touches
  1  durable_task_history.sql                               same locks; rewrites a row that holds only the activity
  2  thread page statements                                 LEFT JOIN durable_task_turns, still one statement
  Σ  0 of these columns, CHECKs, triggers or DEFAULTs on thread.turns
```
ASCII flow:
```
before  progress batch ─► new version of the whole turn row (request, answer, tool calls ride along when inline)
after   progress batch ─► new version of the task-turn row
```
Bloat: one subsystem's payload on every row of another's table; two `DEFAULT` clauses that exist because chat turns must carry a value they never use.
Saving: 0 round trips; a narrower chat turn; progress writes stop copying the turn; the plan's immutability trigger moves to the table that owns the plan.
FK check: new `durable_task_turns.turn_id` → `thread.turns(id)` CASCADE, the primary key; `fk_turns_durable_task_id_scope` stays on the turn (valid).
UUIDv7: `turn_id` is a reference: adheres.
Why safe / risk: medium. The durable-task tables are another reviewer's; this is the thread side. unverified: how often a progress batch lands (subagent: a flush every 250 ms while frames flow, `runner/afr_supervisor/src/activity/mod.rs:57`); counting `durable_task_history.sql` calls over one task run settles what the move saves.
Test: the durable-task integration suites under `daemon/afd_fleet/tests/integration_durable_tasks/` keep their cases; a counted thread page asserts `ran.total() == 1`.
Sign-off: ☐ yes ☐ no

### TS6. Constraints and names the schema should carry
Path and frequency: schema only.
BEFORE
```
  #  where                                                         state
  1  8 of 15 foreign keys are inline and unnamed (section 3)       rule SQL-FKSTATE matches a refusal by constraint name
  2  thread.turns.input_run_id, thread.deliveries.turn_id          no foreign key and no line saying why
  3  thread.turns producer, producer_key, payload_digest           a retry key on an entity table: the "Bad" case of rule SQL-RETRYKEY
     (:19-20, :69-72)                                              (sql.md:145-150), with no exception stated in the slot
  4  an unkeyed producer stores its own row id as text in          an identifier in TEXT, written only to satisfy
     producer_key (turns/admit.rs:99-107)                          ck_turns_producer_all_or_none
  5  runner.events_refuse_update (runner_history.sql:21-25)        a function named for a table that no longer exists
  Σ  0 statements · 8 unnamed constraints · 2 silent gaps · 1 unstated exception · 1 id in TEXT
```
AFTER
```
  1  every foreign key named fk_<table>_<column>
  2  one comment line per absent key, as the runs and items slots already have
  3  the slot states the exception: a turn is its own receipt and is deleted only with its fleet, so the key outlives nothing
  4  producer_key NULL for an unkeyed producer; the CHECK pairs producer with payload_digest only
  5  the function renamed runner.history_refuse_update
  Σ  0 statements · 0 unnamed constraints · 0 silent gaps · 0 ids in TEXT for unkeyed turns
```
ASCII flow:
```
before  refusal ─► match by a name Postgres generated
after   refusal ─► match by the name in the slot
```
Bloat: none in statements; these are the places where the schema does not say what the code relies on.
Saving: 0 round trips.
FK check: all 15 keep their columns and actions; 8 gain names.
UUIDv7: item 4 removes one identifier written as TEXT; the unique key `uq_turns_producer_producer_key` still holds, since NULL keys never conflict.
Why safe / risk: low. Item 4 changes `ON CONFLICT (producer, producer_key)` for unkeyed producers from "never conflicts because the key is the new id" to "never conflicts because the key is NULL": the same outcome.
Test: `afd_db`'s schema tests pin the constraint names; the intake suite under `daemon/afd_turns/tests/` asserts an unkeyed turn stores a NULL key and a counted admit stays at `ran.total() == 1`.
Sign-off: ☐ yes ☐ no

### End-to-end run-through: one plain chat message

First run of the turn, platform model cached, no secrets declared, the run made tool calls, no steer arrives mid-run.

```
BEFORE                                                                              RT   fixed by
--- intake: POST message (daemon/afd_api_tenant/src/handler/fleet/message_steer/mod.rs:157-165)
 1  turns/sql/admit_one.sql                    turns/stage/insert.rs:25-65            1
 2  turns/sql/run_facts.sql                    turns/run_facts.rs:39-64               1   T7
--- assignment: runner pull (fleet/run/pull/select.rs:39-46)
 3  select_ledger_candidates.sql               fleet/run/assign/ledger.rs:114-132     1
 4  BEGIN · assign_turn_head.sql · COMMIT      ledger.rs:160-186                      3
 5  balance read                               fleet/run/start_check/gates.rs:51      1
 6  approved grants                            daemon/afd_gate/src/policy/approved/mod.rs:65-73   1
 7  BEGIN · lock_issue_scope · lock_host ·
    insert_run_with_turn · COMMIT              fleet/run/issue/mod.rs:98-145          5
 8  turn-checkpoint resume, 10 statements      fleet/run/deliver/issue.rs:94-103     12   T1
 9  select_finished_calls.sql                  issue.rs:104-111                       1   T6
10  history page                               fleet/run/history.rs:178-197           1
11  select_calls_of.sql × N                    history.rs:251-254                     N   T2
12  memory window                              fleet/run/deliver/window.rs:24-33      1
--- run: runner verbs
13  select_run_thread.sql · context/load.sql   fleet/run/context.rs:67-87             2   T8
14  assign_inputs.sql × K                      fleet/run/fold.rs:118-119              K   T4
15  BEGIN · live run · served turns ·
    upsert_tool_calls · COMMIT                 fleet/run/tool_detail/store.rs:38-53   5   T3
--- report
16  BEGIN · commit_report.sql · COMMIT         fleet/run/commit/mod.rs:122-125,307    3   T5
                                                                       Σ  38 + N + K

AFTER
 intake 1 · assignment 14 (1 + 3 + 1 + 1 + 5 + page 1 + calls 1 + memory 1)
 context 1 · fold ask 1 · tool records 1 · report 1                     Σ  19
```

Line 4 stays at 3 RT: the `ROLLBACK` at `ledger.rs:179-181` undoes the thread's fence bump when no head is stamped, so the transaction is load-bearing. Line 12 belongs to the memory reviewer; unverified: a second statement when shared entries exist (`daemon/afd_memory/src/load.rs:61`).

Off the per-message path: a renewal is one statement per runner per 10 s, plus a pre-read when rows are not kept (`fleet/run/renew/batch/frame.rs:32-35`; `daemon/afd_fleet/tests/integration_renew_batch.rs:146` asserts 2), plus a balance read every third tick (`daemon/afd_runner/src/timing/mod.rs:58`, subagent).

### T1. Skip the turn-checkpoint resume for a turn that never checkpointed
Path and frequency: per run issued for a chat turn: every chat message's first run and every replacement run. It runs with the feature off: `fleet/run/deliver/issue.rs:94-103` tests only `issued.task.is_none()`, and `AGENTSFLEET_RESUME_FROM_CHECKPOINT` defaults to `false` (`daemon/main/src/preflight/runtime.rs:111`; `deploy/fly/agentsfleetd-prod/agentsfleetd.toml:85`).
BEFORE  (`fleet/run/deliver/issue.rs:94-103` → `fleet/run/turn_checkpoint/head.rs:26-33`)
```
  #  statement file                                         touches                              lock                RT
  0  BEGIN (guard.rs:58-61)                                                                                          1
  1  durable_task/sql/run_scope.sql (guard.rs:120)          thread.runs                          none                1
  2  durable_task/sql/lock_scope.sql (guard.rs:127)         identity.workspaces, fleet.fleets    FOR KEY SHARE × 2   1
  3  afd_runner capacity/sql/share_host.sql (guard.rs:63)   runner.runners                       FOR SHARE           1
  4  durable_task/sql/lock_thread.sql (guard.rs:138)        thread.threads                       FOR NO KEY UPDATE   1
  5  turn_checkpoint/sql/lock_run.sql (guard.rs:145)        thread.runs, reads threads/fleets/turns  FOR UPDATE      1
  6  turn_checkpoint/sql/lock_turn.sql (guard.rs:157)       thread.turns                         FOR UPDATE          1
  7  turn_checkpoint/sql/fresh_clock.sql (guard.rs:80)      none: SELECT clock_timestamp()                           1
  8  turn_checkpoint/sql/head.sql (allocation.rs:22)        thread.turns, 0 rows                 FOR NO KEY UPDATE   1
  9  fresh_clock.sql (allocation.rs:27)                     none                                                     1
 10  fresh_clock.sql (guard.rs:102)                         none                                                     1
 11  COMMIT (guard.rs:103)                                                                                           1
  Σ  10 statements · 12 round trips · 6 row locks · 0 index writes
```
AFTER
```
  0 statements when the assignment row says the turn never checkpointed and is not an answer.
  assign_turn_head.sql `stamped` (:78-93) returns two more columns, same statement, +0 RT:
      a.next_checkpoint_generation IS NOT NULL AS recovering
      a.producer                                  (the answer test of lock_run.sql:15-28)
  resume() runs exactly as today when `recovering`, or when the turn is an answer.
  Σ  0 statements · 0 round trips · 0 row locks
```
ASCII flow:
```
before  assign ─► issue ─► resume: BEGIN, 6 locks, 3 clocks, head? ─► "none" ─► COMMIT ─► history
after   assign (says: no head) ─► issue ─────────────────────────────────────────────────► history
```
Bloat: 6 row locks and 3 lone clock reads to read one column the assignment statement already had under its own lock; `assign_turn_head.sql:76` already tests `a.head_checkpoint_id IS NULL`.
Saving: −12 round trips (−10 statements) per run.
FK check: reads `fk_turns_head_checkpoint` (valid); changes none.
UUIDv7: `thread.turns.id`, `head_checkpoint_id`: adhere.
Why safe / risk: low. `head.sql:3` answers only when `next_checkpoint_generation IS NOT NULL`. The three statements that write it (`head_insert.sql`, `head_allocate.sql`, `head_swap.sql`) run inside a guard that requires the caller's run to hold the thread at the exact fence (`guard.rs:68`). The assignment bumped that fence in the statement that read the column (`assign_turn_head.sql:14-48`), and the new run has not reached its runner, so no head can appear in between. An answer's run restores the asking turn's head (`lock_run.sql:15-28`) and keeps today's path. Given up: the guard's second proof of host, fence and fleet status, which the issue transaction made one step earlier (`fleet/run/issue/mod.rs:98-145`).
Test: new `daemon/afd_fleet/tests/integration_issue_statements.rs` on `counted_database()` and `Window` (`statements.rs:55-64, 145-157`), shaped like `integration_assignment_delivery.rs:31-45`: a first-run pull asserts `ran.calls_containing("AS next_generation") == 0` and a `transactions_begun` delta of 2; a turn seeded with a head asserts 1.
Sign-off: ☐ yes ☐ no

### T2. History: read a page's tool calls in one statement
Path and frequency: per chat message, at assignment.
BEFORE  (`fleet/run/history.rs:229-267`)
```
  #    statement file                                       touches                          lock   RT
  1    history page read (history.rs:178-197)               thread.turns                     none   1
  2    sql/history/select_calls_of.sql, turn 1 (:251-254)   thread.items, idx_items_turn_id  none   1   own pool checkout (:206)
  ...  one per finished turn of the page
  N+1  select_calls_of.sql, turn N                          thread.items                     none   1
  Σ  N + 1 statements · N + 1 round trips · N + 1 pool checkouts · 0 row locks   (N ≤ 100, HISTORY_PAGE_TURNS, history.rs:52)
```
AFTER
```
  1  history page read                                      thread.turns                     none   1
  2  select_calls_of.sql with `turn_id = ANY($3)`           thread.items                     none   1
     ordered as the loop walks (page order, fencing_token, sequence); a running
     sum(octet_length(arguments::text) + octet_length(output)) OVER (that order)
     stops the rows at the frame budget the loop stops at today (history.rs:257)
  Σ  2 statements · 2 round trips · 1 pool checkout · 0 row locks
```
ASCII flow:
```
before  page ─► turn 1 calls ─► turn 2 calls ─► ... ─► turn N calls      (N + 1 checkouts)
after   page ─► calls of every turn on the page, cut at the frame        (1 checkout)
```
Bloat: an N+1 read; each iteration also takes and returns a pool connection.
Saving: −(N − 1) round trips per chat message; −29 at 30 earlier turns, −99 at a full page.
FK check: reads through `fk_items_turn_id` (valid); changes none.
UUIDv7: `thread.items.turn_id`, bound as an array of `Uuid7`: adheres.
Why safe / risk: low to medium. Same rows, same order, same stop. The loop stops when the frame is full, so the statement must stop at the same byte budget (`MESSAGE_BYTES_MAX`, the transport's frame, not a new limit); without the cut it would read every output of 100 turns where the loop read a few.
Test: extend the history suite beside `daemon/afd_fleet/tests/integration_run_gates/access_history_faults.rs` with a counted case: three finished turns with calls, then `ran.calls_containing("FROM thread.items") == 1` for the pull.
Sign-off: ☐ yes ☐ no

### T3. Tool-record post in one statement
Path and frequency: once per run that made tool calls. The runner posts all records at settle (`runner/afr_supervisor/src/run_loop/settle.rs:28, 83-94`); a second body only past 32 MiB (subagent: `runner/afr_supervisor/src/records/mod.rs:30`).
BEFORE  (`fleet/run/tool_detail/store.rs:29-59`)
```
  #  statement file                                         touches                          lock                    RT
  0  BEGIN (store.rs:38)                                                                                             1
  1  live_run.sql + FOR NO KEY UPDATE OF l + judged clock
     (store.rs:39, :122-134; sql/tool_detail.rs:25-29)      thread.runs ⋈ turns ⋈ threads    NO KEY UPDATE, the run  1
  2  sql/select_served_turns.sql (store.rs:46, :138-154)    thread.turns                     none                    1
  3  sql/upsert_tool_calls.sql (store.rs:49-52, :95)        thread.items                     row writes              1
  4  COMMIT (store.rs:53)                                                                                            1
  Σ  3 statements · 5 round trips · 1 row lock · 3 index entries per stored call (items PK, uq_items_run_id_sequence, idx_items_turn_id)
```
AFTER
```
  1  one autocommit statement:
       run     AS MATERIALIZED (live_run.sql ... FOR NO KEY UPDATE OF l)
       judged  AS MATERIALIZED (run_expires_at > clock_timestamp(), read after the lock)
       stored  AS (INSERT ... ON CONFLICT ... RETURNING sequence)   -- already joins the served-turn test (upsert_tool_calls.sql:14-17)
       SELECT the fence facts and the stored sequences                                                               1
  Σ  1 statement · 1 round trip · 1 row lock · same index entries
```
ASCII flow:
```
before  BEGIN ─► lock run ─► which turns are served? ─► upsert ─► COMMIT
after   lock run + judge + upsert, answering what it stored
```
Bloat: statement 2 recomputes a predicate statement 3 joins anyway; it exists only to name the skipped calls, which is the posted set minus the returned sequences. `BEGIN`/`COMMIT` wrap what one statement holds.
Saving: −4 round trips per run with tool calls. Fallback that keeps the transaction and drops only statement 2: −1.
FK check: `fk_items_run_id`, `fk_items_turn_id` (valid), unchanged.
UUIDv7: `thread.items.id`, minted at `store.rs:73`: adheres.
Why safe / risk: low to medium. The run lock lasts to the statement's end, which is where the transaction ended. The clock must stay a `MATERIALIZED` step that depends on the locked row (rule SQL-LOCKCLOCK), as `fleet/run/sql/standing.rs:19-36` explains.
Test: `daemon/afd_fleet/tests/integration_report_items.rs`, counted: around `record_tool_calls` (the call shape at `integration_item_retention.rs:34-38`) assert `ran.total() == 1` and a `transactions_begun` delta of 0.
Sign-off: ☐ yes ☐ no

### T4. Ask for folded messages only when one waits
Path and frequency: per model call. The runner asks before every model call and once after the answer; the first ask is skipped when the assignment said nothing waits (`rustd/guffbolt/src/drive/mod.rs:146, 317`, subagent; `runner/afr_agent/src/loop/conversation.rs:17-21`).
BEFORE  (`fleet/run/fold.rs:118-119`)
```
  #  statement file               touches                                              lock                                  RT
  1  sql/run/assign_inputs.sql    fleet.fleets (:30-34), thread.threads (:35-39),      KEY SHARE, NO KEY UPDATE, SHARE       1   × K
                                  thread.runs (:40-54), thread.turns
  Σ  K statements · K round trips · 3K row locks   (K + 1 when the assignment said a message waits)
```
AFTER
```
  1  assign_inputs.sql, once, after the answer (the ask at drive/mod.rs:317)                                                 1
  +1 per "input waits" frame the daemon sends down the run's stream when it admits a steer for the fleet
  Σ  1 statement · 1 round trip · 3 row locks when no steer arrives mid-run
```
ASCII flow:
```
before  model call 1 ◄ ask   model call 2 ◄ ask   ...   model call K ◄ ask   answer ◄ ask
after   model call 1         model call 2         ...   model call K         answer ◄ ask
                                   ▲ ask only here, if the daemon said a steer came in
```
Bloat: a poll. Each empty ask still takes three row locks, one of them `FOR NO KEY UPDATE` on the thread row that renewal and report also lock.
Saving: −(K − 1) round trips per run; −3 at four model calls.
FK check: none touched.
UUIDv7: none touched.
Why safe / risk: medium. This needs one new downward frame, so it is Indy's call and not a mechanical fix; daemon and runner ship from one commit, so no version split. The invariant: a steer is a durable queued turn whether or not it folds. A lost frame delays the fold to the after-answer ask or leaves the message for the next run; it cannot drop it. Without the frame there is no saving to take here.
Test: `runner/afr_agent/src/loop/fold_tests/mod.rs:59-60` already pins the ask count per model call (subagent); the daemon side counts `ran.calls_containing("input_run_id")` over a four-call run in `daemon/afd_fleet/tests/integration_run_folds/`.
Sign-off: ☐ yes ☐ no

### T5. Report: no transaction around a report that needs one statement
Path and frequency: per run report, for a run with no durable task, a verdict that is not "waiting", and no folded messages read: the plain chat answer.
BEFORE  (`fleet/run/commit/mod.rs:116-173, 244-318`)
```
  #  statement file                              touches                                             lock                         RT
  0  BEGIN (commit/mod.rs:122)                                                                                                    1
  1  sql/commit_report.sql (commit/mod.rs:123-125)  billing.usage_lines, thread.runs, thread.turns,  scope (:42-47), thread and   1
                                                 thread.items, thread.threads, thread.deliveries,    run NO KEY UPDATE (:56-73)
                                                 runner.history
  2  COMMIT (commit/mod.rs:307)                                                                                                   1
  Σ  1 statement · 3 round trips
```
AFTER
```
  1  sql/commit_report.sql, autocommit                                                                                            1
  Σ  1 statement · 1 round trip      (the transaction stays for task runs, waiting verdicts and reports that read folds)
```
ASCII flow:
```
before  BEGIN ─► commit_report.sql ─► (nothing else for a plain chat) ─► COMMIT
after   commit_report.sql
```
Bloat: transaction control around a single atomic statement; the three follow-ups it exists for (`commit/mod.rs:252-272`, `:277-291`, `:296-306`) do not run for a plain chat.
Saving: −2 round trips per plain chat report.
FK check: `deliveries.fleet_id`, `history.runner_id` (valid), unchanged.
UUIDv7: delivery id, receipt and audit id minted at `commit/mod.rs:184-191`: adhere.
Why safe / risk: medium. Every write in the statement hangs off `guard` (`commit_report.sql:80-92`), so the repricing and fenced answers wrote nothing and their rollback (`commit/mod.rs:139, 155`) undoes nothing. unverified: that the caller knows "no durable task" before the statement; today it reads `has_durable_task` from the answer (`commit_report.sql:248`, `commit/mod.rs:252`). `fleet/run/settle.rs:66-67` and the `Reported` type settle it; if the fact is not kept, keep the transaction.
Test: `daemon/afd_fleet/tests/integration_report_statement.rs:92-122` already asserts `ran.total() == 1`; add a `transactions_begun` delta of 0 (`statements.rs:87-100`), and 1 for a waiting verdict.
Sign-off: ☐ yes ☐ no

### T6. Skip the finished-calls read on a turn's first run
Path and frequency: per run issued; saves on every first run.
BEFORE  (`fleet/run/deliver/issue.rs:104-111` → `fleet/run/effect/mod.rs:275-290`)
```
  #  statement file                           touches                     lock   RT
  1  sql/effect/select_finished_calls.sql     thread.items ⋈ thread.runs  none   1    (r.turn_id = $2 AND r.id <> $3: 0 rows on a first run)
  Σ  1 statement · 1 round trip
```
AFTER
```
  0 statements when the assignment answered earlier_runs = 0 (assign_turn_head.sql:138-139)
  Σ  0 statements · 0 round trips
```
ASCII flow:
```
before  issue ─► "calls finished by this turn's other runs?" ─► none
after   issue ─► (earlier_runs = 0, already known)
```
Bloat: a read whose answer the assignment statement already returned.
Saving: −1 round trip per first run.
FK check: reads through `fk_items_run_id` (valid).
UUIDv7: none changed.
Why safe / risk: low. `earlier_runs` counts every run row of the turn inside the assignment statement, before this run's insert; the skipped read joins those same rows.
Test: the counted pull of T1: `ran.calls_containing("effect_key") == 0` on a first run, 1 on a replacement run.
Sign-off: ☐ yes ☐ no

### T7. Steer: answer the disposition from the admit statement
Path and frequency: per chat message sent.
BEFORE  (`turns/view/steer/mod.rs:190-242`)
```
  #  statement file                                    touches                            lock                             RT
  1  turns/sql/admit_one.sql (stage/insert.rs:25-65)   fleet.fleets, thread.turns insert  FOR NO KEY UPDATE, fleet (:14-19)  1
  2  turns/sql/run_facts.sql (run_facts.rs:39-64)      thread.turns, threads, runs        none                             1    second pool checkout
  Σ  2 statements · 2 round trips · 1 row lock · 9 index entries for the new turn
```
AFTER
```
  1  admit_one.sql plus a steer tail, composed with concatcp! the way sql/standing.rs:29-51 composes its variants;
     the tail is run_facts.sql's two CTEs, fed `sequence` and the image flag by the insert's RETURNING                     1
  Σ  1 statement · 1 round trip · 1 row lock · same index entries
```
ASCII flow:
```
before  admit (commit) ─► new connection ─► where did it go? ─► answer
after   admit, answering where it went
```
Bloat: a second statement and a second pool checkout for an advisory label.
Saving: −1 round trip per chat message.
FK check: `fk_turns_thread_id`, `fk_turns_workspace_id` (valid), unchanged.
UUIDv7: `thread.turns.id` minted at `turns/admit.rs:98`: adheres.
Why safe / risk: low to medium. The label is advisory by its own comment (`run_facts.sql:4-6`). The facts would be read on the admit statement's snapshot instead of after the commit, so they can be one step late in the direction that comment already allows. The tail must take the new row from `RETURNING`; a scan cannot see it in the same statement.
Test: the steer suite under `daemon/afd_turns/tests/view/`, counted: `ran.total() == 1` around `Steer::append`, for a first send and for a repeat.
Sign-off: ☐ yes ☐ no

### T8. Context load in one statement; `thread.compactions` keyed by its thread
Path and frequency: once per chat run, at its start (subagent: `runner/afr_agent/src/loop/summary.rs:35-39`).
BEFORE  (`fleet/run/context.rs:60-89`)
```
  #  statement file                                       touches                                    lock   RT
  1  sql/context/select_run_thread.sql (context.rs:68)    thread.runs                                none   1
  2  turns/context/load.sql (turns/context/mod.rs:107)    thread.compactions, idx_compactions_thread_id  none   1
  Σ  2 statements · 2 round trips · one UUIDv7 minted and discarded (context.rs:84)
```
AFTER
```
  1  SELECT l.fleet_id, l.fencing_token, l.status, c.document
       FROM thread.runs l LEFT JOIN thread.compactions c ON c.thread_id = l.fleet_id
      WHERE l.id = $1 AND l.runner_id = $2                                                                  1
  Σ  1 statement · 1 round trip · no id minted
  schema, in place: thread.compactions (thread_id UUID PRIMARY KEY REFERENCES thread.threads ... ON DELETE CASCADE, ...);
  drop `id` and idx_compactions_thread_id
```
ASCII flow:
```
before  which thread does this run hold? ─► that thread's document
after   the run's thread and its document, joined
```
Bloat: two reads where the second is keyed by the first's answer; a surrogate key beside a unique parent key.
Saving: −1 round trip per chat run; −1 index on the table.
FK check: `compactions.thread_id` → `thread.threads(id)`: valid, and becomes the primary key.
UUIDv7: `thread.compactions.id` is dropped; nothing else changes.
Why safe / risk: low. The fence and status refusal (`context.rs:77-81`) still runs before the document is used. The save path stays at two statements; a save happens only when the window compacts (subagent: `runner/afr_agent/src/loop/context/mod.rs:125-142`).
Test: counted case beside the context tests in `daemon/afd_fleet/tests/`: `ran.total() == 1` around `load_context`.
Sign-off: ☐ yes ☐ no

### T9. Web call: prove the run once per transaction
Path and frequency: per web search or extract tool call.
BEFORE  (`fleet/run/web/search.rs:40-97`, `fleet/run/web/reserve.rs:38-110`)
```
  #      statement file                                 touches                          lock             RT
         authorize(None)
  0      BEGIN (reserve.rs:44)                                                                            1
  1      web/sql/policy.sql (:45)                       fleet.fleets ⋈ thread.runs       FOR SHARE OF f   1
  2      web/sql/thread.sql (:52)                       thread.threads ⋈ thread.runs     FOR SHARE OF t   1
  3      SELECT_STANDING_SHARED (:92)                   thread.runs ⋈ turns ⋈ threads    FOR SHARE OF l   1
  4      web/sql/holds_thread.sql (:100)                thread.threads                   none             1
  5      COMMIT (:79)                                                                                     1
  6      web/sql/landed.sql (receipt.rs:47)             thread.run_web_calls             none             1
         authorize(Some(vendor))
  7      BEGIN                                                                                            1
  8-11   policy · thread · standing · holds_thread      as 1-4                           as 1-4           4
  12     web/sql/reserve.sql (reserve.rs:67)            thread.run_web_calls upsert      row write        1
  13-14  standing · holds_thread again (reserve.rs:77)  as 3-4                                            2
  15     COMMIT                                                                                           1
  16     web/sql/answered.sql (receipt.rs:95)           thread.run_web_calls             row write        1
  Σ  13 statements · 17 round trips · 6 row locks · the run row read 7 times, the thread row 8 times
```
Not counted: the vendor key reads (`search.rs:61, 103`), which belong to the secrets reviewer.
AFTER
```
         authorize(None)
  1      one proof statement, autocommit: MATERIALIZED steps lock fleet, thread and run (SHARE, today's order),
         read clock_timestamp() once, answer status, egress policy, fence facts and both deadlines          1
  2      landed.sql                                                                                         1
         authorize(Some(vendor))
  3      BEGIN                                                                                              1
  4      the proof statement                                                                                1
  5      reserve.sql                                                                                        1
  6      one re-proof after the counter lock (run and thread deadlines against the clock)                   1
  7      COMMIT                                                                                             1
  8      answered.sql                                                                                       1
  Σ  6 statements · 8 round trips · 6 row locks
```
ASCII flow:
```
before  [BEGIN policy thread standing holds COMMIT] landed [BEGIN policy thread standing holds reserve standing holds COMMIT] answered
after   [proof] landed [BEGIN proof reserve re-proof COMMIT] answered
```
Bloat: four statements read one join (run, fleet, thread); `live_run.sql:6` already joins the thread that `thread.sql` and `holds_thread.sql` read again.
Saving: −9 round trips per dispatched web call (−5 and −4).
FK check: `run_web_calls.run_id` → `thread.runs(id)` (valid), unchanged.
UUIDv7: `run_id` only: adheres.
Why safe / risk: low to medium. Lock order and strengths are unchanged; the clock is read after the locks (rule SQL-LOCKCLOCK); the reservation still rolls back when the re-proof fails.
Test: counted case beside `fleet/run/web/tests.rs` as an `integration_*` test: one search with one vendor asserts `ran.total() == 6` and a `transactions_begun` delta of 1.
Sign-off: ☐ yes ☐ no

### T10. `thread.runs`: make renewals heap-only
Path and frequency: per live run, every renewal. The runner renews all its live runs in one frame every 10 s (subagent: `daemon/afd_runner/src/timing/mod.rs:43`).
BEFORE  (`fleet/run/renew/batch/frame.rs:82-113`; the same write in `fleet/run/sql/meter_run.sql:58-60`)
```
  #  statement file                          touches                                                    lock                    RT
  1  sql/renew_batch.sql `moved` (:121-126)  UPDATE thread.runs SET run_expires_at, last_metered_at,    NO KEY UPDATE (:69-79)  1 per frame
                                             updated_at
     index entries written per run, per renewal:
       runs primary key                             new entry
       idx_runs_turn_id_fencing_token               new entry
       idx_runs_fleet_id_status_fencing_token       new entry
       idx_runs_runner_id_created_at_id             new entry
       idx_runs_runner_id_status_run_expires_at     key changed                (thread_runs.sql:53-54)
       idx_runs_run_expires_at_unbilled             key and predicate changed  (thread_runs.sql:59-61)
  Σ  1 statement · 1 round trip per frame · 6 index writes per live run per renewal (2,160 per run-hour)
```
AFTER
```
  schema/20261108123200_thread_runs.sql, in place:
    idx_runs_runner_id_status_run_expires_at (runner_id, status, run_expires_at)  →  (runner_id, status)
    idx_runs_run_expires_at_unbilled  →  dropped; its one reader, the runner-delete probe
      (daemon/afd_runner/src/sql/runner_admin/delete_runner_if_in_state.sql:7-8), walks idx_runs_runner_id_created_at_id
  Σ  1 statement · 1 round trip per frame · 0 index writes per renewal while the page has room
```
ASCII flow:
```
before  renew ─► new row version ─► 6 new index entries (two indexes hold the moving deadline)
after   renew ─► new row version on the same page, no index entry
```
Bloat: the deadline that moves every 10 s sits in one index key and in another's key and predicate, so Postgres cannot take the heap-only path. `thread.threads` avoids exactly this on purpose (`thread_threads.sql:26-27`).
Saving: 0 round trips; −6 index writes per live run per renewal.
FK check: `runs.runner_id` → `runner.runners(id)` keeps an index that leads with `runner_id`: valid.
UUIDv7: none touched.
Why safe / risk: medium. The readers of `(runner_id, status, run_expires_at)` (`insert_run_with_turn.sql:19-21`, `renew_batch.sql:54-55`, `daemon/afd_runner/src/capacity/sql/census.sql:6-8`, `daemon/afd_gateway/src/connection/sql/select_runner_live_runs.sql:10-11`) still seek `(runner_id, status)` and filter the deadline on the heap; a runner's active set is bounded by its worker count. The runner-delete probe reads one runner's run history once per delete, a rare operator action. unverified: the plans and the heap-only rate; `EXPLAIN (ANALYZE, BUFFERS)` over seeded rows (rule SQL-PLAN) and `pg_stat_user_tables.n_tup_hot_upd` settle them.
Test: `statements.rs` counts statements, not index writes, so `daemon/afd_fleet/tests/integration_renew_batch.rs:84-146` keeps `ran.total() == 2` and adds a read of `pg_stat_user_tables`: after one frame the `n_tup_hot_upd` delta for `thread.runs` equals its `n_tup_upd` delta.
Sign-off: ☐ yes ☐ no

### T11. `thread.threads`: one key, and no index on the park stamp
Path and frequency: schema; index writes per report and per assignment on a fleet whose sandbox parks.
BEFORE  (`schema/20261108123650_thread_threads.sql`)
```
  columns   id UUID PRIMARY KEY (:7) · fleet_id UUID NOT NULL REFERENCES fleet.fleets (:8) · CHECK (id = fleet_id) (:16)
  indexes   primary key (id) · idx_threads_fleet_id (:21) · idx_threads_last_runner_id_parked (:23-24) · idx_threads_last_runner_id (:28)
  addressed by `fleet_id` in about 30 statement files and by `id` in about 10 (grep of thread.threads joins under daemon/afd_*/src)
  per parked message: commit_report.sql `released` sets park_expires_at (:207-219), insert_run_with_turn.sql `held` clears it (:23-31)
  Σ  0 extra statements · 4 indexes · up to 7 index writes per message on a parking fleet (2 full rewrites: 4 on set, 3 on clear)
```
AFTER
```
  thread.threads (fleet_id UUID PRIMARY KEY REFERENCES fleet.fleets(id) ON DELETE CASCADE, ...)
      keyed by its parent, as fleet.activity_counters is (fleet_activity_counters.sql:5; the SQL-ID exception)
  drop  id · ck_threads_id_is_fleet · idx_threads_fleet_id · idx_threads_last_runner_id_parked
  keep  idx_threads_last_runner_id: serves the SET NULL and the census parked count (census.sql:9-14) with a heap filter
  thread.turns.thread_id and thread.compactions.thread_id reference thread.threads(fleet_id)
  Σ  0 statements changed in count · 2 indexes · park set and clear are heap-only when the runner is unchanged
```
ASCII flow:
```
before  thread row: id ══ fleet_id (CHECK) · two ways to address it · 4 indexes
after   thread row: fleet_id is the key    · one way               · 2 indexes
```
Bloat: one fact stored twice and kept equal by a CHECK; a spare non-unique index; a partial index whose predicate column flips on every parked message.
Saving: 0 round trips; −2 indexes; −7 index writes per parked message.
FK check: `threads.fleet_id` → `fleet.fleets(id)` becomes the key (valid); `fk_turns_thread_id` and `compactions.thread_id` re-point to it; `threads.last_runner_id` keeps its index (valid).
UUIDv7: the thread's key is the fleet's id: adheres.
Why safe / risk: medium. About ten statements change a column name; the rule that a thread's id is its fleet's id becomes structural instead of checked. The census parked count loses its dedicated index. unverified: its plan; `EXPLAIN (ANALYZE, BUFFERS)` over a runner with many threads settles it.
Test: `afd_db`'s `test_every_sql_file_prepares` proves every renamed statement; the assignment and report suites (`integration_assignment_delivery.rs`, `integration_report_statement.rs`) keep their counts.
Sign-off: ☐ yes ☐ no

### T12. Turn-checkpoint commands: one guard statement, no lone clock reads
Path and frequency: per save (Begin and Commit), before every model call after the first when the flag is on; 0 today, the flag being off. Also every resume that finds a head. The seven `runner.checkpoint*` tables are another reviewer's; this counts the shared guard, the clock reads and the `thread.*` writes.
BEFORE  (Begin `fleet/run/turn_checkpoint/plan.rs:42-65`; Commit `commit.rs:35-60`; lines from the subagent, guard and allocation re-opened)
```
  #      statement file                                                touches                                   RT
         Begin
  0      BEGIN                                                                                                   1
  1-6    run_scope · lock_scope · share_host · lock_thread ·
         lock_run · lock_turn (guard.rs:120-164)                       6 row locks, as T1                        6
  7      fresh_clock.sql (guard.rs:80)                                 none                                      1
  8-9    head_insert.sql · head.sql (allocation.rs:13, :22)            thread.turns UPDATE, FOR NO KEY UPDATE    2
  10     fresh_clock.sql (allocation.rs:27)                                                                      1
  11     operation_replay.sql (plan.rs:93)                             thread.replay_receipts read               1
  12-14  abandon_stale · pending · ready_count (allocation.rs:32-47)   runner.checkpoints                        3
  15     fresh_clock.sql (allocation.rs:66)                                                                      1
  16     head_allocate.sql (allocation.rs:79)                          thread.turns UPDATE                       1
  17     fresh_clock.sql (allocation.rs:87)                                                                      1
  18-20  plan_insert · operation_insert · pages_allocate (:93-110)     runner.checkpoints, thread.replay_receipts, runner.checkpoint_pages   3
  21     plan.sql                                                      runner.checkpoints FOR UPDATE             1
  22     fresh_clock.sql (pins.rs:81)                                                                            1
  23     pin_insert.sql                                                runner.checkpoint_pins                    1
  24     fresh_clock.sql (guard.rs:102)                                                                          1
  25     COMMIT                                                                                                  1
         Commit: BEGIN · the same 6 guard statements · clock · head.sql · clock · plan.sql · pin.sql · clock ·
         select_secret_envelope.sql · clock · commit.sql · head_swap.sql · pin_release.sql · clock · plan.sql ·
         latest_save_notice.sql · clock · COMMIT                                                                 23
  Σ  45 statements · 49 round trips · 12 lone clock reads · 3 UPDATEs of thread.turns per save
```
AFTER
```
  the guard as one statement: ordered MATERIALIZED lock steps (scope, host, thread, run, turn) ending in one
  clock_timestamp() read, the shape commit_report.sql:42-77 already has          7 statements → 1, per command
  every later clock proof rides the statement that took the lock or made the write
  (a MATERIALIZED clock step, or RETURNING clock_timestamp())                    5 statements → 0, per command
  Σ  23 statements · 27 round trips · 0 lone clock reads
```
ASCII flow:
```
before  BEGIN ─► lock ─► lock ─► lock ─► lock ─► lock ─► lock ─► clock? ─► work ─► clock? ─► work ─► clock? ... ─► COMMIT
after   BEGIN ─► locks + clock ─► work (+clock) ─► work (+clock) ... ─► COMMIT
```
Bloat: `SELECT clock_timestamp()` sent alone six times per command (`guard.rs:85-99`), where rule SQL-LOCKCLOCK puts the clock in a step of the locking statement; six statements to take locks one statement can take in the same order. Separately, `head_allocate.sql` changes `next_checkpoint_generation`, a column in the predicate of `idx_turns_id_recovering` (`thread_turns.sql:110-111`), so each save rewrites every index entry of the turn's row (10 for a chat turn; TS2 removes this).
Saving: −22 round trips per save (49 → 27); a resume that finds a head saves the same guard and clock share.
FK check: `fk_turns_head_checkpoint` is checked at `COMMIT` (deferred) after `head_swap.sql`; valid and unchanged.
UUIDv7: checkpoint id and page ids minted at `allocation.rs:88-91`; `replay_receipts.resource_id` likewise: adhere.
Why safe / risk: medium. Lock order and strengths must not change, and each clock must still be read after its lock wait. The index rewrite is left to the checkpoint reviewer: `maintenance_candidates.sql:2-7` pages turns through that index, and the alternative is paging from `runner.checkpoints`, which is their table.
Test: a counted save in `daemon/afd_fleet/tests/` for an API-only turn: `ran.calls_containing("clock_timestamp()")` shows no statement whose whole text is the clock read, and `ran.total() == 23` over Begin plus Commit.
Sign-off: ☐ yes ☐ no

### T13. Turn ids minted by Postgres: mint them in `af_core::id`
Path and frequency: per activity turn (a save-size notice) and per access receipt; both rare.
BEFORE  (`turns/view/activity.rs:108-116` and `:135-145`)
```
  #  statement file                                 touches                                          lock   RT
  1  turns/view/sql/insert_turn.sql                 thread.turns; id = COALESCE($2, uuidv7()) (:6),  none   1
                                                    $2 bound None (activity.rs:110)
  1  turns/view/sql/insert_access_activity.sql      thread.turns, one row per granted fleet;         none   1
                                                    id = uuidv7() (:9)
  Σ  1 statement · 1 round trip each · ids minted by the database
```
AFTER
```
  1  insert_turn.sql with $2 always bound, minted by entropy.uuid7(now); the COALESCE goes                  1
  1  read the granted fleet ids                                                                             1
  2  insert_access_activity.sql FROM unnest($fleets, $ids), the ids minted by entropy.uuid7(now)            1
  Σ  insert_turn: 1 statement · 1 round trip. Access receipt: 2 statements · 2 round trips (+1)
```
ASCII flow:
```
before  application ─► INSERT ... uuidv7()            two id sources: af_core::id and Postgres
after   application mints ─► INSERT ... $id           one id source
```
Bloat: none in round trips; this is adherence. `turns/admit.rs:99-103` states the reason itself: one entropy source, so a deployment cannot hold two that disagree.
Saving: 0 on the notice; +1 round trip on the access receipt, a rare path.
FK check: `fk_turns_thread_id`, `fk_turns_workspace_id` (valid), unchanged.
UUIDv7: `thread.turns.id` does not adhere on these two statements today; adheres after.
Why safe / risk: low. Postgres 18's `uuidv7()` yields a valid version 7, so nothing decodes wrongly today; the change is who mints. The alternative is a stated exception in the slot, which is Indy's to grant.
Test: a unit test over the statement texts asserts no product `.sql` file holds `uuidv7(`; the access-receipt integration test keeps its row assertions and counts 2 statements.
Sign-off: ☐ yes ☐ no

### T14. Identifiers held in TEXT and JSON: stop casting and parsing them back
Path and frequency: the approval-continuation history read; otherwise at rest.
BEFORE
```
  #  where                                                        what
  1  fleet/run/sql/history/select_access_asking_turn.sql:8        (g.evidence->>'run_id')::uuid, a run id cast out of JSON
  2  fleet/run/history_assignment.rs:193-195                      producer_key text parsed back into a Uuid7
  3  turns/view/sql/latest_save_notice.sql:11                     request_json ->> 'durable_task_id' compared as text
  4  runner.history.metadata                                      run, fleet and turn ids as JSON text (row.rs:101-106)
  5  thread.turns.actor, producer_key; replay_receipts.scope      ids packed in TEXT
  Σ  0 extra statements · 1 cast · 1 parse-back
```
AFTER
```
  1  the grant's run id in a `run_id UUID` column (the connector reviewer's table); the statement reads it uncast
  2  the asking turn read from thread.turns.resumes_turn_id, already a uuid with a foreign key (thread_turns.sql:32, :65-66)
  3  compare the turn's durable_task_id column (thread_turns.sql:48) where the notice's scope allows
  4  leave, unless the history feed must filter by run; then one `run_id UUID` column
  5  leave: actor and the retry-key shapes are what SQL-ACTOR and SQL-RETRYKEY prescribe
  Σ  0 statements changed in count · 0 casts · 0 parse-backs
```
ASCII flow:
```
before  uuid ─► text in JSON or a key ─► cast or parse ─► uuid
after   uuid ─► uuid column ─► uuid
```
Bloat: a round trip through text for values that are uuids at both ends; the cast also keeps an index from serving the join.
Saving: 0 round trips.
FK check: item 2 uses `fk_turns_resumes_turn_id` (valid). Item 1 would add a column with no foreign key, like every other run reference.
UUIDv7: the cast at item 1 and the parse at item 2 do not adhere today; both adhere after.
Why safe / risk: low. unverified for item 2: that the answer path always sets `resumes_turn_id` where the key is parsed today; `fleet/run/history_assignment.rs:180-200` and the answer's intake settle it. unverified for item 3: that the notice is written with the turn's `durable_task_id` column set.
Test: `daemon/afd_fleet/tests/integration_run_gates/access_history_faults.rs` already drives the access history read; its cases stay green with the cast gone.
Sign-off: ☐ yes ☐ no

### T15. `runner.history` page in one statement
Path and frequency: per runner history page view (operator).
BEFORE  (`daemon/afd_runner/src/view/store.rs:36-63`)
```
  #  statement file                                    touches                                     lock   RT
  0  BEGIN                                                                                                1
  1  runner_view/read_snapshot.sql                     sets the snapshot                                  1
  2  runner_view/runner_exists.sql                     runner.runners                              none   1
  3  runner_view/count_events.sql                      runner.history, COUNT(*) of every match     none   1
  4  list_events_first.sql or list_events_after.sql    runner.history                              none   1
  5  COMMIT                                                                                               1
  Σ  4 statements · 6 round trips
```
AFTER
```
  1  one statement: owner (the runner exists), total (the count), page (the rows), joined from owner
     so an empty page still answers both                                                                  1
  Σ  1 statement · 1 round trip
```
ASCII flow:
```
before  BEGIN ─► snapshot ─► exists? ─► count ─► page ─► COMMIT
after   exists + count + page
```
Bloat: a transaction and a snapshot statement whose only job is to make three reads agree; one statement reads one snapshot by construction.
Saving: −5 round trips per page.
FK check: `history.runner_id` → `runner.runners(id)` (valid), read only.
UUIDv7: `runner.history.id`, the cursor's id: adheres.
Why safe / risk: low. The count still walks every matching row: the table takes 2 rows per chat message and has no retention (`runner_history.sql:1`), so the count grows with everything a runner ever served. That is a retention decision, not a statement fix.
Test: counted case in `daemon/afd_runner/tests/integration_runner_plane/` (which already uses the counter in `report_writes.rs`): `ran.total() == 1` and a `transactions_begun` delta of 0 for a page.
Sign-off: ☐ yes ☐ no
