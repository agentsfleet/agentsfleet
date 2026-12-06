# T area (thread) — adversary verdicts

Reviewed: `docs/reviews/m265-schema/T_thread.md` (TS1–TS6, the run-through, T1–T15) against this repository at `3878295b4`.

Method: static reading only. No git, make, cargo, docker or database was run; nothing in the repository was edited. Every count below is read from source and none is measured. Anything not settled by reading is marked `unverified:`.

Path shorthand: a path with no root is under `rustd/crates/daemon/` (`afd_fleet/src/run/...` is written `run/...` where the area file does the same). `schema/` is `rustd/crates/daemon/afd_db/schema/`. `M265` is `docs/v2/active/M265_001_P1_API_CLI_DOCS_UI_CHAT_RUNS_BESIDE_ITS_TASKS.md`. RT is a round trip (one statement, `BEGIN` or `COMMIT`). A heap-only update is one Postgres can make without writing any index entry.

Headline for the owner:

- Three structural proposals (TS1, TS3, T11) key `thread.threads` by `fleet_id`. M265 §4 puts one row per durable task in that table (`M265:165`, "`id <> fleet_id` marks it, with no new column"), so `fleet_id` cannot be the key. All three reopen that ruling. TS5 reopens M265 §6, and T13 reopens a call of Nov 08, 2026 that is written in the source.
- `thread.threads.resume_context` is written at every report and read by nothing in the product. TS3 moves it to a new table. The right change is to delete it, with its wire field.
- The chat-message figure `38 + N + K → 19` is `41 + N + K → 22` for the same scenario, and N has no ceiling of 100. Detail in section 2.

---

## 1. Verdict table

| ID | title | verdict | corrected saving | one-line reason |
|---|---|---|---|---|
| TS1 | One authority row: the thread names its live run | REOPENS | none as written; proof-text consolidation with no schema change is the part that survives | `fleet_id PK` and "a fleet has at most one live run" contradict M265 §4 (row per task, "no column is added", `M265:84,165`); `live_run_id` is a new column on the row the owner refused columns for (`M265:335`); the thread's deadline is also the assignment lease, the release stamp and the free/busy filter, which the proposal does not replace |
| TS2 | The recovery head leaves `thread.turns` | CORRECTED | 0 writes to `thread.turns` per save holds; 2 row updates per save after the first, not 3; adds one probe per candidate head to the every-pull scan | 36 columns, not 34; 11 statement files read the head, not 7; the saving sits on a path that is switched off and the added probe on one that is on; same table as the checkpoint area's KS1 under another name |
| TS3 | The lease row holds only the lease; per-fleet rows share one key | REOPENS | delete `resume_context` instead: 1 column, 1 bind, 1 statement step, 1 wire field, 0 new tables | keys by `fleet_id` against M265 §4; its premise that the next run reads `resume_context` is false, no product code consumes it |
| TS4 | `runner.history` keeps runner events only | CORRECTED | −2 rows and −2 minted ids per message hold; net −5 index entries, not −6 | the settled arm of the merged feed needs a new index on `thread.runs`; the public feed's event `id` and `metadata` change shape, which needs a docs branch |
| TS5 | Durable-task payload leaves the turn | REOPENS | after M265 §6 only 2 columns, 2 CHECKs and 2 DEFAULTs are left to move, for a new table and a join in 5 viewer statements | M265 §6 deletes `plan` and `plan_digest` with their check and trigger (`M265:91`); TS5 re-homes them in a new table |
| TS6 | Constraints and names the schema should carry | CORRECTED | 0 RT (unchanged) | item 1 cites a rule that does not exist: SQL-FKSTATE matches a name, generated or not; 49 of 76 keys in the schema are unnamed and no thread-area key is matched by name; items 2–5 hold |
| — | Run-through: `38 + N + K → 19` | CORRECTED | `40 + P + N + K → 20 + 2P`; at one history page `41 + N + K → 22`; `44 + N + K → 25` on a host with a decision profile | the memory window is 4 RT, not 1; history is read page after page with no ceiling of 100; three statements of a judged host are missing |
| T1 | Skip the turn-checkpoint resume for a turn that never checkpointed | CONFIRMED | −12 RT per chat run | 10 statements and 12 RT read at `run/turn_checkpoint/head.rs:26-33`, `guard.rs`, `allocation.rs:21-29`; same change as the checkpoint area's K1, and T1's skip test is the safer of the two (section 5) |
| T2 | History: read a page's tool calls in one statement | CORRECTED | −(N − P) per message, P = pages read; larger than claimed on a long thread | "N ≤ 100" is wrong: `run/history.rs:229-267` loops pages until the thread ends or 32 MiB is stored; AFTER is 2 statements per page |
| T3 | Tool-record post in one statement | CORRECTED | −4 RT holds | two things the area file does not say: the fence refusal now made in Rust between statements must move into SQL, and the served-turn join would read the snapshot taken before the run lock |
| T4 | Ask for folded messages only when one waits | CORRECTED | −(K − 1) RT per run holds when nothing foldable arrives | the frame must fire for every admit the fold accepts, not only a steer: Slack mentions today (`assign_inputs.sql:90-91`) and report turns under M265 Dimension 5.2 |
| T5 | Report: no transaction around a one-statement report | CORRECTED | −2 RT, only after one column is added to the pre-read or the kept row | the area file's open question resolves negative: the caller does not know "no durable task" before the statement as built |
| T6 | Skip the finished-calls read on a first run | CONFIRMED | −1 RT per first run | `earlier_runs` is answered by `assign_turn_head.sql:138-139` in the same statement that takes the turn |
| T7 | Steer: answer the disposition from the admit statement | CORRECTED | −1 RT holds on count; risk is medium, not low | today a failed facts read is logged and the send succeeds (`afd_turns/src/view/steer/mod.rs:246-270`); folded in, it fails the admission, and it runs under the fleet row lock the statement's own comment keeps it out of |
| T8 | Context load in one statement; compactions keyed by thread | CONFIRMED | −1 RT per chat run, −1 index | count read at `run/context.rs:67-87`; the join must skip a task run (M265 §1) and reference `thread.threads(id)` |
| T9 | Web call: prove the run once per transaction | CONFIRMED | −9 RT per web call | 13 statements and 17 RT read at `run/web/reserve.rs:38-110` and `search.rs:40-97`; its statements are on M265 §4's edit list, so build it on the re-keyed form |
| T10 | `thread.runs`: make renewals heap-only | CORRECTED | −6 index writes per renewal holds; the price is a runner delete that walks the runner's whole run history | 9 statements seek the `(runner_id, status, run_expires_at)` prefix, not 4; the slot comment says the index being dropped exists to avoid that walk |
| T11 | `thread.threads`: one key, no index on the park stamp | REOPENS | −1 index and −7 index writes per parked message (the park-stamp half only) | `fleet_id PRIMARY KEY` cannot hold N task rows per fleet (M265 §4); `idx_threads_fleet_id` becomes necessary, not spare |
| T12 | Turn-checkpoint commands: one guard statement | CONFIRMED | −22 RT per save (49 → 27) for the parts read | guard and Begin half read; duplicates the checkpoint area's KS3, which lands on 25; unverified: the Commit half's exact order |
| T13 | Turn ids minted by Postgres: mint in `af_core::id` | REOPENS | 0 RT if the exception is written into the slot; the proposal costs +1 RT on every secret create and replace | `afd_turns/src/view/activity.rs:96-97`: "Postgres mints the receipt's identity ... (owner's call, Nov 08, 2026)" |
| T14 | Identifiers in TEXT and JSON: stop casting and parsing | CORRECTED | 0 RT; item 1 alone is buildable | item 1 is the fleet area's F12 on `fleet.approval_gates`; item 2 fixes the wrong value and the statement's comment rules it out; item 3 cannot be written as stated |
| T15 | `runner.history` page in one statement | CONFIRMED | −5 RT per page | 4 statements and 6 RT read at `afd_runner/src/view/store.rs:36-63`; `list_runners` at `:84-122` is a twin left out |

Totals over 21 proposals and the run-through: 6 CONFIRMED, 11 CORRECTED (the run-through included), 5 REOPENS, 0 REJECTED outright. TS3 and T14 each carry a rejected part, named in section 2.

---

## 2. Detail per non-CONFIRMED proposal

### TS1 — REOPENS (M265 §4: row per task, no column added)

What was checked and holds:

- 51 statement files name `thread.threads` and 35 of them also name `thread.runs` (grep over `rustd/crates/**/src/**/*.sql`, schema and tests excluded: `51` and `35`).
- Renewal takes two row locks and writes two rows per run (`run/sql/renew_batch.sql:57-79`, `:121-132`).

Why it reopens:

- M265 §4 gives each durable task its own `thread.threads` row whose `id` is the task's id and whose `fleet_id` is its fleet's, "so `id <> fleet_id` marks it, with no new column" (`M265:165`). The files table says "`ck_threads_id_is_fleet` goes; no column is added (§4)" (`M265:84`). TS1's AFTER is `thread.threads (fleet_id PK, ..., live_run_id UUID REFERENCES thread.runs ...)`: a key that allows one row per fleet, and a new column.
- TS1's row 5, "a fleet has at most one live run: structural, one pointer", is the rule M265 exists to remove. The milestone's title is chat running beside its tasks.
- The owner already refused "a column on `thread.runs` naming its row" and a `durable_task_id` column on `thread.threads` (`M265:335`). A pointer column on `thread.threads` is the same kind of addition.
- TS1 rewrites the statements M265 §4 re-keys: "47 of the 51 statement files that read `thread.threads`" (`M265:85`). Signing both means editing those 47 files twice.

Costs the proposal does not count. `thread.threads.run_expires_at` is not only a second copy of the run's deadline:

1. It is the assignment lease before any run row exists. `run/sql/run/assign_turn_head.sql:24,33` writes it, and the run is inserted in a later transaction. The area file names this gap and leaves it open.
2. It is the thread's last-release stamp, which orders the queue fairly: `run/sql/run/select_ledger_candidates.sql:7` reads it as `released_at` and `:71` sorts on `GREATEST(head.created_at, z.released_at)`. A release writes `clock_timestamp() - interval '1 millisecond'` into it (`run/sql/commit_report.sql:211`). At the same report the run's own `run_expires_at` is overwritten with the metered instant (`commit_report.sql:158`), so the run row cannot supply the release stamp afterwards. TS1 needs a new `released_at` column or a last-run lookup, and names neither.
3. It is the free/busy filter that four reads apply without touching `thread.runs`: `select_ledger_candidates.sql:25` (every runner pull), `run/sql/run/select_waiting_work.sql:17-19`, `afd_turns/src/sql/run_facts.sql:34`, `afd_gateway/src/connection/sql/select_runner_live_runs.sql:13`. With a pointer, each becomes a probe into `thread.runs` per candidate thread.

A wrong detail: the "six-term rule each statement spells out" is not uniform. `run/sql/live_run.sql` composed through `run/sql/standing.rs:29-51` compares the fence and the run's deadline only.

Internal inconsistency: TS1's AFTER drops `run_expires_at` from the thread row; TS3's AFTER keeps it (`T_thread.md:255`).

Correction: the part worth keeping is "one shared proof text with lock variants, the way `standing.rs:29-51` composes". That needs no schema change. Do it inside M265 §4, where the 47 statements are open anyway, so the re-key lands in one text and not a dozen.

### TS2 — CORRECTED

- `thread.turns` has 36 columns, not 34. Counted from `schema/20261108125100_thread_turns.sql:9-60` (the column names, in order, end `... head_checkpoint_id next_checkpoint_generation created_at updated_at`). The "34 → 28" in the area file's section 4 and overview is therefore "36 → 30" with TS2 and TS5 as written.
- 11 statement files read or write the turn's head columns, not 7. The four the area file missed: `run/turn_checkpoint/sql/maintenance_lock_head.sql:1`, `maintenance_operations.sql:3`, `run/sql/run/select_ledger_candidates.sql:43,56`, `run/sql/run/select_waiting_work.sql:30,49`. (`plan.sql` and `plan_insert.sql` match the grep only through `expected_head_checkpoint_id`, a `runner.checkpoints` column.)
- The last two are the cost: the candidate scan runs on every runner pull and the waiting-work probe on every wake check. Each would gain a probe into `runner.turn_heads` per candidate head.
- "3 UPDATEs per save" is true of a turn's first save only. `head_insert.sql` is `UPDATE ... WHERE id = $1 AND next_checkpoint_generation IS NULL` and changes no row afterwards. Later saves make 2 updates.
- The saving is on a path that is off: saves run only with `resume_from_checkpoint`, which is `false` in both deploy configs (`deploy/fly/agentsfleetd-prod/agentsfleetd.toml:85`, and the dev twin). The added probe is on the path that is on.
- Confirmed: the foreign key added by `ALTER`, deferred (`schema/20261122090200_runner_checkpoints.sql:94-96`); the partial index whose predicate column changes (`thread_turns.sql:110-111`).

Correction: sign this or the checkpoint area's KS1, not both. KS1 (`K_checkpoints.md:271-331`) is the same move with one owner table, `runner.checkpoint_owners`, for turns and tasks; TS2's `runner.turn_heads` covers turns only.

### TS3 — REOPENS (M265 §4), and its `last_turn_id` half rests on a false premise

Reopens: `thread.threads (fleet_id PK ...)` and `thread.contexts (fleet_id PK → thread.threads ...)` cannot hold a row per task. M265 Dimension 4.1 also tests that a task row and a fleet row keep separate "token, lease, park and resume context" (`M265:175`).

False premise: the area file says `assign_turn_head.sql:109-112` "reads it for the next run" and that after the change "the assignment reads a typed turn id instead of parsing JSON". Nothing parses it today, and nothing uses it:

- The two reads (`run/sql/run/assign_turn_head.sql:110`, `run/sql/select_fleet_with_thread.sql:6`) fill `Installed.context_json` (`run/installed.rs:39,93,110-112`).
- `grep -rn "\.context_json\|context_json:" --include='*.rs' rustd/crates`, tests set aside, returns only `run/installed.rs`. The consumers of `Installed` read `name` (`run/answer/mod.rs:68`, `run/message/mod.rs:121`), `http_egress` and `package_domains` (`run/deliver/mod.rs:69-70`) and `model_ref` (`run/pull/mod.rs:186`).
- The value is built at `run/finalize.rs:49-55` from the wire's `ReportCheckpoint { last_turn_id, last_response }` (`rustd/crates/protocol/af_wire/src/report/mod.rs:155-165`). The runner fills `last_response` with the whole answer text (`rustd/crates/runner/afr_supervisor/src/report/mod.rs:161-164`), so every report carries the answer twice and stores it twice.
- `last_turn_id` is parsed at `run/report/mod.rs:141` and flows only into that document (`run/commit/mod.rs:194`, `run/commit/steps.rs:65`).

So the area file's open question, whether `last_response` always equals the turn's `answer_text`, does not matter: no reader exists to see a difference.

Correction: delete the column and what feeds it, under SQL-READER (`.orly/standards/domains/sql.md:126-131`, "a column nobody reads is storage and erasure work with no product behind it"): `thread.threads.resume_context`, bind `$36` and the `SET` at `commit_report.sql:212`, the `session` step of `run/sql/apply_report_notice.sql:9-11`, the `installed` step's column, `Installed.context_json`, `checkpoint_document`, and `ReportCheckpoint.last_response` on the wire. That gives TS3's "fixed-width lease row" with no new table. It changes the wording of M265 Dimension 4.1, which is the owner's to approve.

What holds: the index arithmetic (7 → 4), and keying `thread.compactions` by its thread, provided the key is `thread.threads(id)`.

### TS4 — CORRECTED

Confirmed: two `runner.history` rows per chat message, each with 3 index entries and one minted id (`run/sql/run/insert_run_with_turn.sql:77-82`, `run/sql/commit_report.sql:234-237`; indexes `schema/20261108123400_runner_history.sql:12-19`). Of the nine statements that insert into `runner.history`, only these two are run events; the other seven are `afd_runner`'s own. The feed's readers are the three view statements.

Corrections:

- The merged page needs the settled arm ordered by `(settled_at, id)` per runner. `thread.runs` has `idx_runs_runner_id_created_at_id` for the issued arm (`schema/20261108123200_thread_runs.sql:50-51`) and nothing for the settled one, so it either sorts a runner's whole run history per page or gains an index. With the index the net is −5 index entries per message, not −6.
- The feed returns `id, runner_id, event_type, created_at, metadata` (`afd_runner/src/sql/runner_view/list_events_first.sql:1-2`). Derived run events have no row id of their own; a run's id would appear twice (issued, settled), and `metadata` would be built, not stored. That is a change to a public response, so LOCAL.md requires a matching docs branch. The area file calls it "a product call" and does not name the docs change.
- `count_events.sql` becomes a count over three arms, with the event-type filter mapped onto derived names.

### TS5 — REOPENS (M265 §6)

- M265's files table: "`plan`, `plan_digest`, their check and trigger go" from `thread_turns.sql` (`M265:91`), and §6 drops the turn's write-once `plan` while keeping `fleet.durable_task_inputs`. TS5's new `fleet.durable_task_turns (turn_id, plan, plan_digest, activity, activity_sequence, ...)` gives the deleted columns a new home.
- After M265 what is left to move is `durable_task_activity`, `durable_task_activity_sequence`, their 2 CHECKs and 2 DEFAULTs (`thread_turns.sql:52-53,77-79`).
- The read cost is understated: 5 viewer statements select the activity, not 1 (`afd_turns/src/view/history/statement/select_thread_page.sql`, `select_thread_page_after.sql`, `select_thread_filtered.sql`, `select_thread_filtered_after.sql`, `select_detail.sql`), plus `run/activity/durable_task_history.sql`. Each gains a `LEFT JOIN`.
- Confirmed: the progress write locks thread, run and turn and rewrites the whole array (`run/activity/durable_task_history.sql:4-18,35-39`).

Correction: decide it after M265 §6 lands, as "two columns off the turn for one new table and five joins". On the owner's build rules (no bloat, YAGNI) that is hard to justify without the progress-write frequency the area file itself marks unverified.

### TS6 — CORRECTED

- Item 1 says naming is needed because "SQL-FKSTATE matches a refusal by constraint name, so an unnamed one cannot be matched without Postgres's generated name". The rule (`sql.md:295-300`) asks for the SQLSTATE and a name; it does not ask for a hand-written one. The repository already matches generated names: `afd_admin/src/model.rs:26-27` (`platform_defaults_platform_model_id_fkey`, `runners_decision_platform_model_id_fkey`), `afd_admin/src/platform_key.rs:17`.
- No Rust code matches any of the area's 8 unnamed keys: `grep -rn "violates_foreign_key"` over `rustd/crates` finds callers only in `afd_admin` and the checkpoint module.
- Scale: `grep -c "REFERENCES"` over `schema/*.sql` totals 76 and `grep -c "CONSTRAINT fk_"` totals 27. Naming 8 keys in one area leaves 41 unnamed elsewhere. It is a schema-wide style choice for the owner, not a defect in this area.
- Item 2 holds: `thread_turns.sql:36` (`input_run_id`) and `thread_deliveries.sql:12` (`turn_id`) have no key and no comment; the deliveries slot comment explains `workspace_id` only (`:3-4`).
- Item 4 holds: with a NULL key the `already_sent` probe finds nothing and `ON CONFLICT (producer, producer_key)` never fires (`afd_turns/src/sql/admit_one.sql:21-25,44`). The other readers of `producer_key` (`select_repeated.sql:3`, `first_turn.sql:5`, `select_answer_key.sql:3-4`) all address keyed producers. It removes an identifier from TEXT; it removes no index entry, since a B-tree stores NULL keys.
- Item 5 holds (`schema/20261108123400_runner_history.sql:21-29`).

### Run-through — CORRECTED

The area file's arithmetic is right for the lines it lists (`1+1+1+3+1+1+5+12+1+1+N+1+2+K+5+3 = 38 + N + K`), and each listed line matches source. Three lines are wrong or missing.

```
line                               area file   source                                  evidence
12  memory window                  1           4  (BEGIN, SET LOCAL ROLE, read, COMMIT) afd_memory/src/postgres/mod.rs:79-100,
                                               5  with the workspace read grant         afd_memory/src/postgres/read.rs:39-53
                                               6  when shared entries exist             afd_memory/src/load.rs:136-139
10  history page                   1           P = floor(N / 100) + 1                   run/history.rs:229-267
11  select_calls_of.sql            N ≤ 100     N = every finished turn the frame holds  run/history.rs:48-52, :258
 –  judged host (decision profile) absent      +3: decision profile in the issue        run/issue/mod.rs:112-122, issue/decision.rs,
                                               transaction, unfinished tasks,           run/deliver/issue.rs:143-159, :167-195
                                               origin turn
```

- `run/history.rs:48-52`: "A bound on one statement's cost, not on the history, which is read page after page until the thread or the frame runs out". The loop stops when a page comes back short or the stored bytes pass `MESSAGE_BYTES_MAX`.
- The fleet area counts the same memory load as 5–7 RT (`F_fleet.md:881-895`, F7). The two area files disagree by 3 or more on one line; source agrees with F7.

Corrected totals, same scenario (first run, no secrets, no steer, no workspace memory read grant):

```
                              BEFORE                AFTER (T1–T8)
host without a profile        40 + P + N + K        20 + 2P
  one history page (N < 100)  41 + N + K            22
host with a decision profile  44 + N + K            25
example N = 30, K = 4         75  (area file: 72)   22  (area file: 19)
with the fleet area's F7      –                     19 at one page
```

Not counted by either figure: the person's authentication and authorization on the POST (identity area). unverified: a runner verb sent with a bearer credential instead of on the bound stream adds a directory read (`afd_auth/src/authenticate.rs:241-250`); the runner's transport choice per verb settles it.

### T2 — CORRECTED

- The N + 1 loop is confirmed: one `calls_of` per finished turn, each on its own pool checkout (`run/history.rs:199-215`, `:252-255`).
- "N ≤ 100, HISTORY_PAGE_TURNS" is wrong, as above. On a long thread the read is P + N statements with N limited only by 32 MiB of stored history.
- AFTER is 2 statements per page, and the Rust loop keeps its cross-page byte check. Saving is N − P.
- The loop's own comment gives the reason for today's shape: "records carry no cap, so one page's calls could hold many frames before a check after the page ran" (`run/history.rs:226-228`). The area file's running-sum cut answers that. unverified: its plan. Postgres does not stop a `sum() OVER` early, so the statement reads the length of every call on the page, and `octet_length(arguments::text)` de-toasts each `arguments`; `EXPLAIN (ANALYZE, BUFFERS)` on a seeded 100-turn page settles the cost (SQL-PLAN).
- The SQL byte measure will not equal the Rust `stored_bytes` exactly (JSONB renders with spaces). That is safe only in one direction: the statement must read at least what the loop would.

### T3 — CORRECTED (saving holds, two safety details)

- BEFORE confirmed: `BEGIN`, lock the run, served turns, upsert, `COMMIT` (`run/tool_detail/store.rs:36-53`).
- Between statements 1 and 2 Rust refuses a stale fence: `if !target.holds(presented) { return Ok(Kept::Fenced(target)) }` (`store.rs:42-44`). In one statement that test must be a predicate of the insert, and the run's facts must come back even when nothing was stored, for `Kept::NoRun` and `Kept::Fenced`.
- Today statements 2 and 3 each take their snapshot after the run lock is held. In one statement the join to `thread.turns` (`run/sql/upsert_tool_calls.sql:14-17`) reads the snapshot taken before the lock wait. A fold committed while the statement waited (`assign_inputs.sql` locks the run `FOR SHARE`, which waits against `FOR NO KEY UPDATE`) would be invisible, and its records would be dropped as unserved. `run/sql/run/insert_run_with_turn.sql:37-42` describes this hazard and the cure: take the turns with a locking read so the statement follows the committed version.

### T4 — CORRECTED (trigger scope)

- Confirmed: one `assign_inputs.sql` per ask with three row locks (`run/sql/run/assign_inputs.sql:23-29`), asked before each model call and after the answer.
- The area file sends the "input waits" frame "when it admits a steer for the fleet". The fold accepts more than steers: a Slack mention by an allowed person (`assign_inputs.sql:90-91`), and under M265 Dimension 5.2 report turns ("three report turns queued while a chat run is live → that run claims all three", `M265:190`). A frame keyed to steers alone would hold those back until the after-answer ask.
- The frame is a wire change, so the runner protocol's one `VERSION` moves in place (LOCAL.md). The bus is core NATS and holds nothing, so a frame can be lost; the after-answer ask must stay as the backstop, which the area file keeps.
- It is the owner's call, as the area file says.

### T5 — CORRECTED

- BEFORE confirmed: `BEGIN`, `commit_report.sql`, `COMMIT` for a plain chat (`run/commit/mod.rs:122-125,307`).
- The area file left open whether the caller knows "no durable task" before the statement. Two of its three conditions are known from the report itself: the verdict, and `folded_through_sequence` (`run/fold.rs:171-173` returns before any statement when it is none). The third is not known as built: `Reported` (`run/settle.rs:24-50`) and `run/sql/select_run_for_report.sql:1-10` carry no task fact. A kept row does imply a non-task run, since it is kept only when `issued.task.is_none()` (`run/deliver/issue.rs:211-214`), but `Reported` does not record which source filled it. The saving needs one field first: the source on `Reported`, or `durable_task_id IS NOT NULL` in the pre-read.
- Under M265 "every task stop reports", so the task path stays transactional and the split stays.

### T7 — CORRECTED (hidden costs)

- Count confirmed: two statements on two pool checkouts (`afd_turns/src/view/steer/mod.rs:201-242`, `afd_turns/src/run_facts.rs:39-64`).
- Failure behaviour changes. Today the second read is best-effort: "the message is already committed, so a read that fails answers `queued` ... and is logged rather than refused" (`view/steer/mod.rs:246-270`). Folded into the admit statement, a failure or timeout of the facts read fails the admission.
- The read moves under a lock. `admit_one.sql:11-19` holds the fleet row `FOR NO KEY UPDATE` so one message per fleet is written at a time. `run_facts.sql:3-6` says it is "read after the steer's turn committed and outside the fleet lock". Its `earlier_waiting` arm reads every unsettled message between the run's head and the steer (`run_facts.sql:39-55`); inside the admit statement every other sender to the fleet waits for that.
- M265 §4 rewrites `run_facts.sql` ("reads the chat row's live run only", `M265:165`), so the tail must be composed from that form.
- `admit_one.sql` serves every producer. A steer-only tail is a second variant of the intake statement.

Risk is medium. The −1 RT is real; whether it is worth the two behaviour changes is the owner's call.

### T10 — CORRECTED

Confirmed: 6 index entries per run per renewal (`schema/20261108123200_thread_runs.sql:44-61`, primary key plus five); renewal every 10 s (`afd_runner/src/timing/mod.rs:43`); one reader of the unbilled predicate (`afd_runner/src/sql/runner_admin/delete_runner_if_in_state.sql:7-8`).

Corrections:

- Readers of the `(runner_id, status, run_expires_at)` prefix are 9, not 4. Add `afd_runner/src/sql/runner/finish_drain.sql:7-8`, `runner_view/list_runners_first.sql:6`, `runner_view/list_runners_after.sql:6`, `runner_view/runner_detail.sql:18-20`, and `afd_gateway/src/scheduler/lapse/select_outstanding_run_expiry.sql:3-4` (boot only).
- "A runner's active set is bounded by its worker count" is inexact. A lapsed run that nothing has reassigned or stopped keeps `status = active` (it is moved by `assign_turn_head.sql:100-103` on reassignment or by `stop_turn.sql:40`), so the `(runner_id, status)` range holds those too.
- Dropping `idx_runs_run_expires_at_unbilled` sends the delete probe through `idx_runs_runner_id_created_at_id` with a heap fetch per run of that runner. The slot says the index exists "so a runner's delete asks whether it still owes metering without reading its whole history" (`thread_runs.sql:56-58`). The area file states the walk and calls the delete rare; it does not say the walk grows with every run the runner ever served and there is no retention.
- Why the index is rewritten on every renewal: a live run always satisfies `last_metered_at < run_expires_at`, so it sits in the partial index for its whole life, and both columns move each renewal.

Alternative for the owner: a NULL-marker predicate set once when the tail is billed keeps the probe indexed and the renewal heap-only, at the price of one column on `thread.runs` (a different column from the one M265 refused, but still a column). unverified: both plans; SQL-PLAN evidence is due either way.

### T11 — REOPENS (M265 §4)

- `thread.threads (fleet_id UUID PRIMARY KEY ...)` with `id` dropped cannot hold a task's row. M265 keeps `id`, drops only the CHECK, and adds nothing (`M265:84`).
- Once a fleet has several rows, `idx_threads_fleet_id` is the only path from a fleet to its rows and serves the cascade. It stops being "a spare non-unique index".
- What survives: dropping `idx_threads_last_runner_id_parked` (`schema/20261108123650_thread_threads.sql:23-24`). The count holds: setting the park stamp writes 4 index entries and clearing it 3, because the predicate column changes both times. unverified: the census parked count's plan without it (`afd_runner/src/capacity/sql/census.sql:9-14`).
- The fleet area's FS5 proposes the opposite column (`F_fleet.md:513`, keep `id`, drop `fleet_id`). Section 5.

### T13 — REOPENS (a recorded owner's call)

- The ruling is not in the adversary brief's list. It is in the source: `afd_turns/src/view/activity.rs:94-98`, "Postgres mints the receipt's identity, a fresh `UUIDv7`, so a repeated write records again (owner's call, Nov 08, 2026)". An earlier one of the same kind is at `docs/v2/done/M229_001_P1_API_DOCS_INFRA_POSTGRES_SCHEMA_CLEAN_SLATE.md:460` ("`fleet.events.id` \"Postgres uuidv7()\""). The identity area reads it the same way (`I_identity.md:55`).
- The area file says the alternative "is a stated exception in the slot, which is Indy's to grant". It was granted; what is missing is the line in the slot that SQL-ID asks for ("Exceptions are stated in their slot", `sql.md:197`). `schema/20261108125100_thread_turns.sql` does not state it.
- The proposal costs a statement: +1 RT on the access receipt, which runs on every secret create and replace (`afd_vault/src/write.rs:114,193`).
- BEFORE is incomplete. `insert_turn.sql` is bound with no id at three sites, not one: `afd_turns/src/view/activity.rs:110`, `afd_fleet_lifecycle/src/creation/patch.rs:166-168` (a model change), and through `record_on` from `afd_memory/src/access.rs:157` and `afd_cron/src/store/history/mod.rs:34` (schedule create, edit, fence and completion). "Both rare" understates a path that fires per schedule completion.

Correction: one comment line in the `thread.turns` slot naming the exception and its date. 0 RT.

### T14 — CORRECTED

- Item 1 (the run id cast out of JSON, `run/sql/history/select_access_asking_turn.sql:8`) is confirmed, and it is the only identifier cast in product statements. The table is `fleet.approval_gates` (`:12`), the fleet area's, not a connector table. The fleet area already proposes it as F12 with `call_run_id UUID` and `call_number BIGINT` (`F_fleet.md:1071-1102`). One proposal, one column name.
- Item 2 is rejected as written. What `run/history_assignment.rs:193-195` parses back from `producer_key` is the gate's action id (bound third at `run/history_assignment.rs:82`, matched to `g.action_id` at `select_access_asking_turn.sql:13`), not the asking turn. The asking turn is a second parse-back, from `request_json` (`:181-183`). `resumes_turn_id` holds the asking turn (`afd_approval/src/inbox/resolve/mod.rs:266-273`), but it cannot be relied on here: `run/sql/history/select_answer_key.sql:1-2` says "The ledger records the producer and key at admission, before waking runners. The continuation view's resumes_turn_id may still be getting materialized." Admission does not write it (`grep -n resumes_turn_id` over `afd_turns/src/sql/admit_one.sql` and `afd_turns/src/admit.rs` is empty). The fix that works is for admission to write `resumes_turn_id`; the action id stays in the key.
- Item 3 cannot be written as stated. The notice turn is inserted through `afd_turns/src/view/sql/insert_turn.sql:4-5`, whose column list has no `durable_task_id`, so the column is NULL on every notice. The checkpoint area's K4 deletes this walk altogether (`K_checkpoints.md:711-741`).
- Items 4 and 5 ("leave") are right.

---

## 3. UUIDv7 and foreign-key table checks

### UUIDv7 table (27 rows in the area file, `T_thread.md:30-56`)

Rows checked against schema and the cited mint site: 22 of 27.

| row | checked | result |
|---|---|---|
| `thread.threads.id`, `fleet_id`, `last_runner_id` | `schema/20261108123650_thread_threads.sql:7-9`; `afd_fleet_lifecycle/src/creation/sql/insert.sql:17-19`; `assign_turn_head.sql:24` | match |
| `thread.threads.resume_context` | `:13`; `run/finalize.rs:49-55`; `commit_report.sql:212`; `apply_report_notice.sql:10` | match; the proposed remedy is wrong (TS3) |
| `thread.turns.id`, intake | `afd_turns/src/admit.rs:98,138` | match |
| `thread.turns.id`, activity rows | `afd_turns/src/view/sql/insert_turn.sql:6`; `activity.rs:110`; `insert_access_activity.sql:9` | match, with two errors below |
| `thread.turns` reference columns | `thread_turns.sql:36` and the key list at `:61-68` | match |
| `thread.turns.producer_key` | `afd_turns/src/admit.rs:104-107`; `run/history_assignment.rs:193-195` | match; the value parsed back is the gate's action id |
| `thread.turns.request_json` | `afd_turns/src/view/sql/latest_save_notice.sql:11` | match |
| `thread.items.id` | `run/tool_detail/store.rs`; `rustd/crates/runner/afr_supervisor/src/client/run_verbs/mod.rs:260-262`; `afd_api_runner/src/handler/runner/effect.rs:47-52` | match |
| `thread.runs.id` and references | `schema/20261108123200_thread_runs.sql:9-10`; `run/issue/mod.rs:111` (`self.mint(now)`) | match |
| `thread.compactions.id`, `thread_id` | `schema/20261108123655_thread_compactions.sql:7`; `run/context.rs:84` ("a read never uses it"), `:118` | match |
| `thread.deliveries.id`, `receipt`, references | `schema/20261108122700_thread_deliveries.sql:6-14`; `afd_outbound/src/worker/mod.rs:180` | match |
| `thread.replay_receipts.operation_id` | the area file marks it unverified | settled: both callers parse it as `Uuid7`, `afd_fleet_lifecycle/src/creation/create.rs:85` and `run/turn_checkpoint/guard.rs:176-178`; the parser refuses any version but 7 (`rustd/crates/foundation/af_core/src/id.rs:274-276`) |
| `thread.replay_receipts.resource_id` | `run/turn_checkpoint/allocation.rs:87-88` | match |
| `thread.run_web_calls.run_id` | `schema/20261127164600_thread_run_web_calls.sql:14` | match |
| `fleet.activity_counters.fleet_id` | `schema/20261108123000_fleet_activity_counters.sql:5` | match |
| `runner.history.id` | `afd_runner/src/silence.rs:79,148`; `afd_runner/src/heartbeat/mod.rs:239-241` | match; the registration row the area file marks unverified is settled: `afd_runner/src/store.rs:116-118` mints it with `entropy.uuid7(now)` |
| `runner.history.metadata` | the two audit steps (TS4) | match |
| minting path | `rustd/crates/foundation/af_crypto/src/entropy.rs:124-126`; `af_core/src/id.rs:155-170` | match |

Not sampled: `thread.turns.actor`, `thread.items` reference columns, `thread.items.effect_key`, `thread.replay_receipts.scope`, `thread.run_web_calls.effect_key`.

Greps re-run: `gen_random_uuid`, `uuid_generate`, `new_v4`, `now_v7`, `Uuid::new_v` appear in one test only (`afd_db/tests/integration_uuid_text.rs:39`). `uuidv7()` appears in the two product statements named. One identifier cast, `select_access_asking_turn.sql:8`. All as the area file says.

Errors found:

1. The activity-row verdict, "does not adhere to SQL-ID", omits the recorded owner's call (`afd_turns/src/view/activity.rs:96-97`). The accurate verdict is "exception by the owner's call, not stated in the slot".
2. The same row lists one binder of `insert_turn.sql` with no id; there are three (`activity.rs:110`, `afd_fleet_lifecycle/src/creation/patch.rs:166-168`, and `record_on`'s callers in `afd_memory` and `afd_cron`).
3. `thread.turns` is called a 34-column table three times (`T_thread.md:105,138,204`); it has 36.
4. The `producer_key` row and T14 call the parse-back a way to recover the asking turn; it recovers the gate's action id.
5. The `resume_context` row proposes a typed `last_turn_id` column; the column has no reader to serve.

### Foreign-key table (15 declared keys, `T_thread.md:71-85`)

All 15 rows checked against the slots: 15 of 15 match on columns, referenced table, delete action and line. The split of 8 inline unnamed and 7 named is right (`grep -n "REFERENCES\|CONSTRAINT fk_"` over the ten slots, plus the `ALTER` at `schema/20261122090200_runner_checkpoints.sql:94-96`).

Absent-key table (6 rows): `thread.turns.input_run_id`, `thread.deliveries.turn_id` and the `thread.runs` scope columns checked; all match. `thread.runs` states its reason at `thread_runs.sql:2-5`.

Errors found:

1. The naming note (`T_thread.md:98`) reads a requirement into SQL-FKSTATE that it does not contain (TS6).
2. No wrong key, cascade or index claim was found. The observation that `runner.history` cascades with its runner while `thread.runs` is set to NULL is accurate and is the owner's retention question, as the area file says.

---

## 4. Missed refactors

1. **Delete `thread.threads.resume_context` and the wire's `last_response`.** Written at every report, read by nothing (evidence under TS3). It removes a JSONB copy of every answer from the row each renewal rewrites, a second copy of the answer from every report frame, one step of `apply_report_notice.sql`, and one field of `Installed`. This is the largest finding the area file was one grep away from.
2. **The history read grows with the thread.** Every chat message's assignment re-reads every finished turn of the thread, up to 32 MiB, in P + N statements (`run/history.rs:229-267`). T2 turns that into 2P; nothing bounds what is read. unverified: whether `thread.compactions` records a turn watermark the read could start from; `afd_turns/src/context/` and the runner's `loop/summary.rs` settle it. A watermark is a product fact, not an invented limit.
3. **The memory window on the assignment path is 4–6 RT**, counted as 1 in the run-through. The fleet area's F7 owns the fix; the thread run-through should carry the real number.
4. **A judged host's three statements per chat run** (decision profile, unfinished tasks, origin turn; `run/issue/mod.rs:112-122`, `run/deliver/issue.rs:143-195`) are neither counted nor examined. This is the path M265 ships on. unverified: whether the origin read can ride the assignment statement, which already holds the turn.
5. **`list_runners` is T15's twin**: `BEGIN`, snapshot, count, page, `COMMIT`, 5 RT (`afd_runner/src/view/store.rs:84-122`). Same cure.
6. **T10 and TS4 meet at one marker.** A settle or billed marker on `thread.runs` gives T10 a partial index whose predicate does not move on renewal, and gives TS4 its `settled_at`. The area file proposes the column in TS4 and drops the index in T10 without joining the two.
7. **Proof-text consolidation with no schema change** (the surviving part of TS1), done inside M265 §4.
8. **A flag gate for T1.** `run/deliver/issue.rs:94-103` runs the resume probe with the feature off. Skipping it when `resume_from_checkpoint` is false is a one-line test. unverified: an answer's run whose asking turn kept a head from a time the flag was on; `run/turn_checkpoint/sql/lock_run.sql:20-28` shows the walk would find it, so the gate changes behaviour in that one case.
9. **Admission should write `resumes_turn_id`.** `select_answer_key.sql:1-2` exists because the column "may still be getting materialized" when a runner is woken. Writing it in `admit_one.sql` removes that statement from the approval-continuation history load and the race behind it.
10. **`insert_run_with_turn.sql:71-76` writes `runner.runners.run_version` on every issue**, the row every heartbeat also writes. It belongs to the runner area and is not in either file's proposals. unverified: its reader and whether it can leave the hot row.

---

## 5. Cross-area conflicts

| with | what conflicts | evidence |
|---|---|---|
| Fleet, FS5 | Three incompatible keys for `thread.threads`: T11 and TS3 keep `fleet_id` and drop `id`; FS5 keeps `id REFERENCES fleet.fleets(id)` and drops `fleet_id`; M265 keeps both and drops only the CHECK. FS5 reopens M265 §4 as well: a task row's `id` is a task id and cannot reference `fleet.fleets`. | `T_thread.md:781-785`; `F_fleet.md:513-515`; `M265:84,165` |
| Fleet, FS1 | FS1 merges `fleet.durable_task_inputs` into items. The owner ruled "Keep inputs table (Recommended)". Not a thread proposal, but TS5 leans on the same tables. | `F_fleet.md:14,204`; adversary brief |
| Fleet, F12 | T14 item 1 and F12 are one change on `fleet.approval_gates`, with different column names (`run_id` against `call_run_id`). | `T_thread.md:895`; `F_fleet.md:1071-1102` |
| Fleet, F7 | The run-through counts the memory window as 1 RT; F7 counts 5–7 for the same call. Source agrees with F7. | `T_thread.md:409`; `F_fleet.md:881-895` |
| Fleet, FS2 and F4 | Both edit the ledger steps of `commit_report.sql` and `renew_batch.sql`, which TS1, TS4, T5 and T10 also edit. Order the edits or they collide. | `F_fleet.md:82,342-355` |
| Checkpoints, KS1 | TS2's `runner.turn_heads` and KS1's `runner.checkpoint_owners` are two tables for one fact. KS1 covers turns and tasks. | `T_thread.md:208-213`; `K_checkpoints.md:296-310` |
| Checkpoints, K1 | T1 and K1 are the same proposal with different skip tests. T1 keeps the probe when the turn's `producer` is the answer producer; K1 when `resumes_turn_id IS NOT NULL`. `lock_run.sql:26-27` steps on both conditions together, so either is sound in a settled row, but `select_answer_key.sql:1-2` says `resumes_turn_id` can still be unset when a runner is woken, and `producer` is written at admission (`admit_one.sql:30-33`). T1's test is the safe one. | `T_thread.md:449-453`; `K_checkpoints.md:572-577` |
| Checkpoints, KS3 | T12 and KS3 are the same guard merge. Both count 49 RT before; T12 lands on 27 and KS3 on 25, because KS3 also folds the second lock of the turn row (`head.sql`) into the guard. Sign one. | `T_thread.md:827-835`; `K_checkpoints.md:411-415` |
| Checkpoints, K4 | K4 adds `thread.threads.save_refused_at`. That is a new column on the row M265 adds none to, and it works against TS3's "the lease row holds only the lease". It also deletes the statement T14 item 3 edits. | `K_checkpoints.md:723-727`; `M265:84` |
| Checkpoints, KS4 | KS4 moves checkpoint keys off `thread.replay_receipts`; the thread file's verdict on that table is "leave". Compatible, but the thread file's UUIDv7 row for `scope` then describes only the fleet-create key. | `K_checkpoints.md:449-456`; `T_thread.md:110` |
| Identity | Agrees with this file on T13: it records the Postgres-minted receipt id as "the owner's call of Nov 08, 2026" needing a yes or no, where the thread file proposes to change it. | `I_identity.md:55` |
| M265 §4 | TS1, TS3, T11, T3, T7, T8 and T9 all edit statements on §4's list of 47. §1–§3 are done in the drill-evidence worktree and §4 waits for the owner, so every one of these should be built on the re-keyed statements, after §4. | `M265:85,165-171` |
| Thread, internal | T15 counts what TS4 shrinks; TS1 and TS3 disagree on whether the thread row keeps `run_expires_at`; TS5 and TS2 both quote "34 columns". | `T_thread.md:164-166,255,105` |

---

## What was not settled

- unverified: T12's Commit half, statement by statement. `owner.fresh()` call sites were found by grep at `guard.rs:80,102`, `allocation.rs:27,66,87`, `pins.rs:81,255`, `commit.rs:231`, `folds.rs:44`; the order within one Commit was not walked.
- unverified: every query-plan claim in T2, T10, T11 and TS4. Each needs `EXPLAIN (ANALYZE, BUFFERS)` over seeded rows (SQL-PLAN) and, for the heap-only claims, `pg_stat_user_tables.n_tup_hot_upd`.
- unverified: the `$n::uuid` bind sites the area file itself left open (`T_thread.md:63`).
- unverified: T4's runner side (`rustd/guffbolt/src/drive/mod.rs`) was read for the ask count only, not for where a new frame would be handled.
