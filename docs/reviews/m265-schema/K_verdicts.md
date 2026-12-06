# K — Checkpoints and runners: adversary verdicts

Target: `docs/reviews/m265-schema/K_checkpoints.md`, against `agentsfleet` at `3878295b4`.
Static reading only. No statement, test or query plan was run. Every count below was re-derived from the Rust callers and the `.sql` files.

Short paths are the area file's: `tc/` = `rustd/crates/daemon/afd_fleet/src/run/turn_checkpoint/`, `dc/` = `.../afd_fleet/src/durable_task/checkpoint/`, `dt/` = `.../afd_fleet/src/durable_task/`, `run/` = `.../afd_fleet/src/run/`, `rn/` = `rustd/crates/daemon/afd_runner/src/`, `rec/` = `rustd/crates/runner/afr_supervisor/src/recovery/`, `schema/` = `rustd/crates/daemon/afd_db/schema/`, `wire/` = `rustd/crates/protocol/af_wire/src/`. `M265:n` is line n of the M265_001 spec.
RT = one round trip to Postgres. FK = foreign key. HOT = a heap-only update, one that writes no index entry.

Bottom line, five facts the area file does not weigh:

1. **The turn save and restore path is switched off.** `resume_from_checkpoint` defaults to false (`rustd/crates/daemon/main/src/preflight/runtime.rs:111`) and is false in both deploy files (`deploy/fly/agentsfleetd-dev/agentsfleetd.toml:85`, `deploy/fly/agentsfleetd-prod/agentsfleetd.toml:85`). The runner takes no save without it (`rustd/crates/runner/afr_agent/src/loop/recovery_boundary.rs:210-213`). So 49, 67 and 119 RT are costs of a path that runs zero times today. Only K1's probe runs on every chat assignment (`run/deliver/issue.rs:94-103`, not gated). No "Path and frequency" line in the area file says this.
2. **KS1 and TS2 put the head in two different tables.** They do not agree. Section 2a.
3. **Round trips:** 49 → 25 → 9 and 67 → 19 hold as arithmetic, each with one correction. 89 → 50 does not reproduce: it is 53. Section 2b.
4. **Both defects are real.** Task receipts and completed purge rows are never deleted; the 65th restore of one generation is refused. KS4's cure for the first is the "Bad" example of rule SQL-RETRYKEY. Section 2c.
5. **No proposal in area K reopens an owner ruling.** Two neighbours do (section 5).

## 1. Verdict table

| ID | title | verdict | corrected saving | one-line reason |
|---|---|---|---|---|
| KS1 | One owner row holds the head for turns and tasks | CORRECTED; task half REJECTED | Own RT saving is −1 per turn Begin after KS3, 0 after K2 (not −5). Index entries: 24 on a first save, 12 on each later one → 0. Task side: 0 RT | Disagrees with TS2; its head FK names a KS2 column; 4 of its 5 RT are KS3's; hides a per-poll probe and three task writers outside checkpoints; the saving sits on a switched-off path |
| KS2 | One implementation over `owner_id` | CORRECTED | "About 39 statement files" is an estimate; 11 → 7 indexes holds only with KS1's both-owner row | BEFORE counts verified (99 files, 703 lines, 11 indexes, chain walk in 10 files). It is the only reason for a both-owner table, so signing it decides KS1 against TS2; build after M265 §4 |
| KS3 | One guard statement, no lone clock reads | CORRECTED | 49 → 25 holds (Begin 14, Commit 11); file command 16 → 5 holds; task open 7 → 2 is −4, not −5, once K7 lands | Precedent verified. An answer run locks two different turn rows; the host verdict is Rust in another crate; M265 §4 edits the same statements; same change as T12 (27) |
| KS4 | Retry key on the checkpoint row | CORRECTED | Rule-keeping form: −1 RT per turn Begin, +1 sweep statement. As written (−2, −1) it needs KS3 and a change to SQL-RETRYKEY | Leak confirmed. The cure is that rule's "Bad" example and runs opposite to the fleet area's FS1 |
| KS5 | Identifiers out of TEXT | CORRECTED | 0 RT, as stated | `action_group_id` is a version 7 identifier held as a pattern-checked `String`, so its column is `UUID`, not "its wire type" |
| KS6 | Constraint and index repairs | CORRECTED | As stated: −1 index entry and −1 key check per insert; purges bounded | Items 1, 3, 4, 6, 7 verified. Item 2 standalone breaks the 100-line slot cap; item 4 touches five more test sites than named |
| K1 | No resume probe for a turn with no checkpoint | CORRECTED | −12 RT and −6 row locks per assignment, as stated | Count verified. Use T1's skip test (`producer`), not `resumes_turn_id`; add the flag gate; same proposal as T1, sign once |
| K2 | API-only save in one command | CORRECTED | 49 → 25 on today's guard holds; 9 needs K2 + KS3 + K3 + K4 together | Runner reconcile compares against Begin's descriptor; the receipt table refuses `UPDATE`; path is switched off |
| K3 | Files-path re-reads and empty statements | CORRECTED | Rows 1–6 and 8 as stated; restore −14 holds only with an idempotent Adopt | Row 7 as written makes a retried Adopt fail with Conflict |
| K4 | Marker column for the save notice | CONFIRMED | −1 RT per Commit | Its "unverified" is settled: the refusal recorder has two callers |
| K5 | Pages in batches | CORRECTED | 23P → 10 and 17P → 6 hold. Commit with files is 25 + 3P, not 23 + 3P; one batch and one page is 121, not 119; the flat figure is 53 (55), not 51 | One listed statement is wrong; the turn page is 512 KiB; the task Commit already has the set statements |
| K6 | `RETURNING` on Objects and Uploads | CONFIRMED | −1 RT per batch | Double reads verified on the turn side; task side sampled by count |
| K7 | Task re-reads | CORRECTED | 89 → 76 holds; 89 → 53 with KS3, K4, K5, K6 (52 with KS4), not 50; Plan is 10, not 7 | KS3's −5 counts `read.sql` again after K7 removed it. Its "unverified" is settled |
| K8 | Reader-pin cap removed | CONFIRMED | −1 RT per Read (−2 once two clock reads sit side by side) | No live filter, no pin deleter, one new pin per restoring run |
| K9 | Sweeps in sets | CONFIRMED | −16 RT per 4 purges; −(3 + 3P) per due turn | 23 and 9 + 3P verified from the callers |
| K10 | Host lock strength | CONFIRMED | 0 RT; lock waits only | Lock strengths verified; the owner's call, as the proposal says |
| K11 | Heartbeat without the empty park clear | CONFIRMED | −1 RT per beat on a host with no park | Verified; leans on an index T11 drops (section 5) |

Tally: 6 CONFIRMED, 11 CORRECTED (one with a REJECTED half), 0 REOPENS.

## 2. Detail

### 2a. Where the head lives: KS1 and KS2 against TS2

They disagree, and one of them must go.

```
                 TS2 (T_thread.md:189-233)             KS1 (K_checkpoints.md:296-311)
table            runner.turn_heads                     runner.checkpoint_owners
owners           turn only                             turn and task
key              turn_id PRIMARY KEY                   id = COALESCE(turn_id, durable_task_id), two CHECKs
head FK          (head_checkpoint_id, turn_id)         (head_checkpoint_id, id)
                 -> runner.checkpoints (id, turn_id)   -> runner.checkpoints (id, owner_id)
cycle            "no ALTER, no cycle"                  one cycle-closing ALTER remains
task head        stays on fleet.durable_tasks          moves to the owner row
```

Evidence against KS1 as written:

- **Not buildable in its own order.** The area file orders KS1 before KS2 (`K_checkpoints.md:251`), yet KS1's head key targets `runner.checkpoints (id, owner_id)` and `owner_id` exists only after KS2 (`K_checkpoints.md:311,357`). Standalone, the key must be two keys on today's targets `(id, turn_id)` and `(id, durable_task_id)` (`schema/20261122090200_runner_checkpoints.sql:95-100` show the present form).
- **The −5 RT is mostly KS3's.** Of the seven head-state RT (`K_checkpoints.md:277-283`), rows 2, 3, 5 and 6 are the two `head.sql` locks and their clock reads. KS3 folds exactly those into the guard (its own recount: Begin 14, Commit 11, neither holding `head.sql`). That leaves `head_insert`, `head_allocate`, `head_swap`. KS1 makes three into two: −1 RT per Begin. K2 already folds all three into one `head_allocate` with no new table (`K_checkpoints.md:649`), so after K2 the RT saving of KS1 is 0.
- **Index churn is overstated by one update.** `head_swap.sql` sets only `head_checkpoint_id`, which is in no index and no index predicate (`schema/20261108125100_thread_turns.sql:107-111`), so it is HOT-eligible today. The two updates that cannot be HOT are `head_insert.sql` and `head_allocate.sql`, which change `next_checkpoint_generation`, the predicate column of `idx_turns_id_recovering`. That is 24 index entries on a first save and 12 on each later one, not "up to 24" per save. None of the three sets `updated_at`.
- **Hidden cost: three statements on the runner's poll path read the head.** `run/sql/run/select_ledger_candidates.sql:43,56` and `run/sql/run/select_waiting_work.sql:30,49` read `head_checkpoint_id` beside `run/sql/run/assign_turn_head.sql:76`. KS1 names only the last. Each of the other two gains a probe into the new table per candidate, on a path that is on, to save writes on a path that is off. The bench `rustd/crates/e2e/af_e2e/benches/recovery/measure.rs:103` reads the column too.
- **Task half, REJECTED.** `checkpoint_cleanup_at` is written by three statements that are not checkpoint commands: `dt/waits/sql/transition.sql:4`, `dt/sql/usage_record.sql:23`, `dt/sql/control.sql:6`. Each would need a second row write, on an owner row that may not exist yet. `checkpoint_id` is read by `dt/report/row.sql:4`, `dt/sql/accepted_inputs.sql:8` and `dt/sql/read.sql:4,17`. Commit still writes the task row for `resource_version` (`dc/sql/durable_task_checkpoint.sql`), which KS1 admits (`K_checkpoints.md:316`). Net: 0 RT saved, one more row per task, three more two-row writes. The fleet area says the opposite: `fleet.durable_tasks` "leave (already the denormalized head)", because the pointer on one row "is what makes one-statement transitions possible" (`F_fleet.md:160`), and F3 writes `checkpoint_cleanup_at` inside the transition statement (`F_fleet.md:673`).
- **The cited precedent is leaving.** KS1 pins `id` "the way `thread.threads` pins `id = fleet_id`" (`schema/20261108123650_thread_threads.sql:16`). M265 §4 removes that CHECK: a task's row has `id <> fleet_id` (`M265:165`).
- **Rule SQL-READER** (`.orly/standards/domains/sql.md:126`) wants a new table to say why it is not a column. For a turn, the columns exist and one index is the whole defect.

Correction: three forms, cheapest first.

```
A  no new table   drop idx_turns_id_recovering; page maintenance from runner.checkpoints by turn_id
                  (uq_checkpoints_turn_id_generation, schema/…090200:81). All three head updates
                  become HOT-eligible. 0 new tables, −1 index, 0 new probes on the poll path.
B  TS2            runner.turn_heads, turn only. Removes the two columns; adds the poll-path probes.
C  KS1 + KS2      runner.checkpoint_owners, both owners. Only worth it if KS2 is signed, because
                  owner_id cannot carry a cascade without one parent table.
```

Form A has one wrinkle, the one the old scan named (`scan_report.md:447-449`). `tc/sql/maintenance_operations.sql` deletes a settled turn's receipts 100 at a time (`tc/maintenance.rs:8,173-181`) and keeps the turn a candidate until none is left (`tc/maintenance.rs:143-146`). Paging from `runner.checkpoints` loses that turn once its last generation is deleted. Dropping the invented `LIMIT` closes it: the delete then finishes in the transaction that removes the last generation. `BATCH = 100` is already on K8's list of unnamed numbers.

My call: A now if the owner wants the churn gone before the flag turns on; C only as part of a signed KS2; never B and C together. T's adversary reached the same "sign one, not both" (`T_verdicts.md:85,315`).

### 2b. The round-trip claims

Recounted from `tc/guard.rs:53-107`, `tc/plan.rs:25-66`, `tc/commit.rs:28-93,205-236`, `tc/restore.rs:18-93`, `tc/head.rs:26-47`, `tc/pins.rs:74-198`, `dc/plan.rs:31-118`, `dc/commit.rs:26-209`, `dt/guard.rs:77-120`, `dt/execution.rs:44-87`.

| claim | today | after | verdict |
|---|---|---|---|
| API-only turn save | 49 (Begin 26, Commit 23), 12 lone clock reads | 25 with KS3 alone; 9 with K2 + KS3 + K3 + K4; 8 with KS4 | Holds. 9 is BEGIN, guard, receipt, `abandon_stale`, `retire_ready`, `head_allocate`, vault read, `plan_insert`, COMMIT. It needs all four proposals, a new wire action and a runner change (K2 below) |
| Turn restore | 67 (resume 15, Read 20, Adopt 17, PinRelease 15) | 19 (6 + 7 + 6 + 0) with KS3 + K3 + K8 | Holds as arithmetic. K3 row 7 must be made retry-safe first (K3 below); the count stays 19 |
| Task save, one batch and one page | 89 (Plan 20, Objects 19, Uploads 14, PageWrite 14, Commit 22) | 76 with K7; **53** with KS3, K4, K5, K6; 52 with KS4 | 89 and 76 hold. 50 does not. After K7 the task guard opens in 6 RT, so KS3 saves 4 per command, not 5. Plan 10, Objects 13, Uploads 8, PageWrite 9, Commit 13. The area file's "Plan 7" (`K_checkpoints.md:860`) has no derivation, and its own per-command figures sum to 46–47, not 50 |
| Turn save with files, one batch and one page | 119 claimed | 51 flat claimed | Today is **121**: Commit with a workspace also runs `lock_storage` and `objects_accept` (`tc/commit.rs:63-66,78-93`), which the area file's "23 + 3 per page" omits. After: 53 from the area file's own per-command numbers, 55 with that pair |

### 2c. The two defects

- **Task receipts never deleted: confirmed.** The only deletes of `thread.replay_receipts` under `src/` are `tc/sql/maintenance_operations.sql` (turn scope) and `rustd/crates/daemon/afd_fleet_lifecycle/src/replay/sql/expire.sql:1` (fleet create). The task scope `<workspace>:durable_task:<task>:checkpoint` (`dc/mod.rs:58-60`) is written by `dc/sql/plan_insert.sql:21-22` and has no deleter and no key, so one row per task Plan outlives the task, the fleet and the workspace.
- **Completed purge rows never deleted: confirmed.** `dc/sql/purge_complete.sql` is an `UPDATE` that sets `completed_at`; no `DELETE FROM runner.checkpoint_purges` exists under `src/`. Deleting on acknowledgement is safe: the primary key is the object id (`schema/20261122090400_runner_checkpoint_purges.sql:5`), the trigger's insert is `ON CONFLICT DO NOTHING` (`schema/20261122090500_runner_checkpoint_objects.sql:45-56`), the object row is already gone, and `acknowledge` ignores the affected-row count (`dc/maintenance/purge.rs:79-84`), so a second daemon acknowledging late is harmless.
- **K8, the 65th restore: confirmed.** `tc/sql/reader_capacity.sql` counts every reader pin of the checkpoint with no `released_at` filter; `tc/pins.rs:161-163` refuses at 64; nothing under `src/` deletes a pin short of deleting its checkpoint; each restoring run inserts one. The count only grows while the head stays, and a refused Read adds no pin, so the refusal repeats on every redelivery. unverified: whether the run loop then fails the turn for good or keeps redelivering; `rustd/crates/runner/afr_supervisor/src/run_loop/turn_recovery.rs:30-50` returns the error upward and `run_loop/work.rs:142` settles what happens next.

### 2d. Per proposal

**KS1 — CORRECTED; task half REJECTED.** Section 2a.

**KS2 — CORRECTED.**
- Verified: 39 + 60 = 99 statement files and 325 + 378 = 703 lines (`wc -l` over `tc/sql` and `dc/sql`); 11 indexes on `runner.checkpoints` (`schema/20261122090200_runner_checkpoints.sql:57-90`); the chain walk in 10 files (grep for `RECURSIVE` among files naming `parent_checkpoint_id`); no runtime statement filters `runner.checkpoints` by `fleet_id` alone (`tc/sql/plan.sql:8` adds it to a primary-key probe), so `idx_checkpoints_fleet_id` serves only the cascade; no table outside the checkpoint slots references `runner.checkpoints` except the two head keys.
- Correction 1: `owner_id … REFERENCES runner.checkpoint_owners (id) ON DELETE CASCADE` needs one parent table for both owners. KS2 therefore forces KS1's task half, which section 2a rejects on its own merits and the fleet area opposes. Sign KS2 only with that cost named.
- Correction 2: the savings are design estimates. "About 60 files" is a sum of guessed verb counts (`K_checkpoints.md:366`); "18 verbs" and "41 pairs" come from a similarity script I could not rerun. unverified: both; rerunning the `difflib` pass settles them.
- Correction 3: outside readers must move with it: `dt/sql/read.sql:17`, `dt/sql/accepted_inputs.sql:8`, `dt/report/checkpoint.sql:1` (`c.durable_task_id`), `dc/sql/retire_lock_turns.sql` (`c.turn_id`).
- Sequence after M265 §4, which edits 47 statements that read `thread.threads` (`M265:85`); `dc/sql/retention_abandon.sql:6` and `tc/sql/lock_run.sql:8-9` join `thread.threads s ON s.fleet_id = l.fleet_id`, which stops being one row per fleet.

**KS3 — CORRECTED.**
- Verified: turn guard 10 RT to open and close; 12 lone clock reads per API-only save; Begin 26 → 14 and Commit 23 → 11 (49 → 25); file command 16 → 5; task open 7 RT. The precedent holds: `dt/decision/sql/issue.sql:26-88` orders six locks in one statement and reads the clock once after them.
- "One row twice" is true only for a run that is not an answer. `lock_turn.sql` binds the run's own turn and `head.sql` the asking turn (`tc/sql/lock_run.sql:15-32`; `tc/allocation.rs:21-29`). For an answer the guard statement must run the walk first and lock two rows in a fixed order.
- The host step is not only a lock. `share_host` lives in `afd_runner` (`rn/capacity/sql/share_host.sql`) and the verdict `can_continue()` is Rust (`tc/guard.rs:63-66`). One `guard.sql` in `afd_fleet` must return the runner columns that verdict reads, or restate the rule in SQL.
- The "owner row" step (`K_checkpoints.md:409`) needs KS1. Without it the turn row carries the head and the guard returns it for free.
- The task figure double counts with K7: after K7 the task guard is 6 RT, so KS3 takes 4.
- T12 is the same change and lands on 27 because it leaves `head.sql` alone (`T_thread.md:801-848`; `T_verdicts.md:317`). Sign one.
- The turn half saves nothing while the flag is off. unverified: whether the task half runs in production today; the callers of `rec/capture.rs` and the runner's `durable_tasks_enabled` settle it.

**KS4 — CORRECTED.**
- The leak is confirmed (2c).
- The cure is the "Bad" example of SQL-RETRYKEY: "an `operation_id` column on `authoring.messages`", with the reason "a retry key must outlive the row it created" (`.orly/standards/domains/sql.md:145-150`). KS4 states the lifetime change itself (`K_checkpoints.md:469`). Its fallback table cascades from the owner row, where the rule's "Good" form has "no foreign keys". Fairness: the schema already bends this rule twice in area K, `runner.decision_calls.operation_id` with `uq_decision_calls_operation` (`schema/20261108125500_runner_decision_calls.sql:16,54`) and the pin's `operation_id`. So this is a rule change for the owner, not a statement trim.
- It runs opposite to the fleet area: FS1 moves two entity-row retry keys out into `fleet.durable_task_receipts`, citing the same rule (`F_fleet.md:58,236`).
- "−2 RT per turn Begin" needs KS3: only a merged guard can carry the replay read. Standalone it is −1.
- `schema/20261122090200_runner_checkpoints.sql` is exactly 100 lines, the SQL-SLOT cap (`sql.md:24`); two columns and a unique index do not fit without KS2.
- Rule-keeping correction: one task-scope delete in the task sweep, the twin of `tc/sql/maintenance_operations.sql`, closes the leak; folding `tc/sql/operation_insert.sql` into `tc/sql/plan_insert.sql`, as `dc/sql/plan_insert.sql:21-22` already does, gives −1 RT per turn Begin.

**KS5 — CORRECTED.**
- Verified: the three `format!` sites (`tc/files.rs:56`, `dc/plan.rs:290,298`, `dt/decision/context.rs:78-92`) and the prefix match (`dt/decision/sql/block_profile_switch.sql:4`, pattern built at `dt/decision/ownership.rs:180`).
- The area file's "unverified" is settled. `action_group_id` is a `String` whose `garde` rule is 36 bytes and a hand-written version 7 pattern (`wire/durable_task/assessment.rs:17-21`). It is a minted identifier, so the new column is `UUID` bound as `Uuid7`. `assessment_key` therefore hides two identifiers, not one. `durable_task_id` and `durable_task_generation` are already typed columns (`schema/20261108125500_runner_decision_calls.sql:13-14`), so the change adds two columns and drops one.
- No pattern-injection risk today: the value is hex and hyphens only.
- unverified: that `idx_decision_calls_unresolved_fleet` (`…125500:72-73`, on `(fleet_id, workspace_id)`) is the plan the equality form picks; rule SQL-PLAN asks for `EXPLAIN (ANALYZE, BUFFERS)`.

**KS6 — CORRECTED.**
- Item 1 verified (see KS2). Item 3 verified against `schema/20261122090100_runner_checkpoint_bases.sql:8,26-27`. Item 4 verified (2c). Item 6 verified: `schema/20261108123100_runner_runners.sql:47` and the insert's `$19::boolean` (`rn/sql/runner/insert_runner_with_history.sql:5,9`); note it is a boolean default, not a static string. unverified: that no test fixture inserts a runner without the column.
- Item 2 standalone adds two composite keys to a slot that is at 100 lines; it fits only with KS2.
- Item 4 undercounts the tests. Beyond the three assertions named, these name the table or the column: `rustd/crates/daemon/afd_fleet/tests/integration_turn_checkpoints/key_fixture.rs:277`, `garbage.rs:190`, `no_read_back.rs:96`, `rustd/crates/daemon/afd_api/tests/integration_admin/checkpoint_key.rs:49`, and `integration_durable_tasks/decisions/checkpoint_refusals/purge.rs:114`. unverified: which of the five need an edit.

**K1 — CORRECTED.**
- Verified: 10 statements, 12 RT, 6 row locks, and the call is not gated (`run/deliver/issue.rs:94-103`). The area file's "unverified" is settled: production assigns only through `assign_turn_head.sql`, bound at `run/assign/ledger.rs:128,174`.
- Skip test: K1 keeps the probe when `resumes_turn_id IS NOT NULL`. `run/sql/history/select_answer_key.sql:1-2` says the producer is recorded at admission while "resumes_turn_id may still be getting materialized". The walk steps on `a.producer = $4` (`tc/sql/lock_run.sql:26`). T1's test, the turn's `producer`, is the safe one. T's adversary found the same (`T_verdicts.md:316`).
- Missing half: gate the call on `checkpoint_resume_enabled()` (`run/store.rs:71`). With the flag off, assignment only hands out a turn whose head is NULL (`run/sql/run/assign_turn_head.sql:76`) and no turn saves, so the probe cannot find anything. The old scan's C1 had this gate; K1 dropped it.

**K2 — CORRECTED.**
- Verified: the 49-row BEFORE and the 9-row AFTER.
- Hidden runner cost. The runner builds the expected descriptor from Begin's plan and refuses a Commit answer that differs (`rec/turn/publication.rs:64-108`, the comparison at `:100`). With one `Save` the daemon mints the checkpoint id, so an uncertain outcome can only be reconciled by replaying the operation id. `publication.rs` and `rec/turn/capture.rs:54-146` both change, and a replayed `Save` needs one plan load.
- "A conflict is the replay" cannot be an upsert: `thread.replay_receipts` refuses `UPDATE` (`schema/20261122090800_thread_replay_receipts.sql`, trigger). It must be `INSERT … ON CONFLICT DO NOTHING RETURNING` joined with a read in one statement. Still 1 RT.
- 9 needs K4 as well (the notice read is gone only because the guard returns the marker). Section 6 of the area file says so; the proposal's own header does not.

**K3 — CORRECTED.**
- Rows 1–6 and 8 verified at the cited callers.
- Row 7 breaks a retry. The runner retries a checkpoint command with `backon` under the same operation id (`rustd/crates/runner/afr_supervisor/src/client/turn_checkpoint.rs:94-101`). Adopt refuses a pin that is not live (`tc/restore.rs:82-85`), and `live` is false once `released` is set (`tc/pins.rs:51-56`). If Adopt releases its pin and its answer is lost, the retry gets Conflict and the restore fails. Today the retry succeeds because the pin is still live.
- Correction: Adopt accepts a pin of this run and fence that Adopt itself released, as the replay of a finished Adopt. Count unchanged (Adopt 6 with KS3, restore 19). unverified alternative: send no PinRelease after a good Adopt and let the 2-minute pin lapse (`tc/mod.rs:43`); `tc/pins.rs:133-160` settles whether a later Read by the same run copes with an unreleased, expired pin.

**K5 — CORRECTED.**
- PageWrite is 20 RT, as stated, but row 15 is wrong. PageWrite does not run `refs_insert.sql`; its only caller is `tc/objects.rs:307`, on registration. The fourth statement is `page_read.sql … FOR UPDATE` (`tc/pages.rs:70`). The AFTER should drop `refs_insert` and either keep one page read for the batch (8 RT) or fold the lock into `page_write` (7 RT).
- Commit with files is 23 + 2 + 3 per page (2b).
- The area file's "unverified" is settled: a turn page is at most 512 KiB (`wire/run/turn_checkpoint/mod.rs:33`), a task page 1 MiB (`wire/durable_task/checkpoint/mod.rs:31`). The frame is 32 MiB and the client checks it (`rustd/crates/runner/afr_supervisor/src/client/turn_checkpoint.rs:87`). unverified: how many pages fit after the page body's JSON encoding, and whether a full-frame batch holds up other frames on the stream (`wire/protocol/mod.rs:23-29` says both directions share one data budget).
- Extend, do not write anew: the task Commit already proves its pages in set statements (`dc/manifest.rs:30-63`, `pages_complete.sql`, `objects_complete.sql`). The per-page Commit loop is the turn owner's only (`tc/manifest.rs:10-48`).

**K7 — CORRECTED.**
- Verified: Plan 20, Commit 22 with three plan loads (`dc/commit.rs:40`, `dc/guard.rs:43`, `dc/commit.rs:147`), the single kept column at `dt/execution.rs:59`, and 89 → 76.
- The area file's "unverified" is settled: under `dc/`, `owned.snapshot` is read only for `context.generation`, `stop_generation`, `covered_input_sequence`, `confirmed_effect_watermark`, `checkpoint_id` and `resource_version` (`dc/commit.rs:69,154-156`, `dc/guard.rs:63-65`, `dc/pins.rs:53-57,117`, `dc/plan.rs:132,221`, `dc/row.rs:106-111`). All are columns of the task row (`dt/sql/read.sql:3-6`); none is the joined `checkpoint_generation` or the effect.
- 50 is 53 (2b).

### 2e. Notes on the CONFIRMED proposals

- **K4.** The recorder's callers are `tc/objects.rs:60` and `dc/objects.rs:120`, which settles its "unverified". The statement is 13 lines of JSON filters with `LIMIT 1` (`rustd/crates/daemon/afd_turns/src/view/sql/latest_save_notice.sql`). Note for the owner: the column lands on `thread.threads`, which M265 gives one row per task "holding only its fence"; the column is NULL on a task's row because the task marker lives on `fleet.durable_tasks`.
- **K6.** `matching` runs twice (`tc/objects.rs:107,118`). Task side confirmed by count only.
- **K8.** Section 2c.
- **K9.** Purge: claim is 3 RT, each acknowledgement 5 (`dc/maintenance/purge.rs:58-90`; `dc/maintenance/mod.rs:112-124` runs two lock statements), so 23 per four. Turn retention: 6 + 3P + 3 (`tc/maintenance.rs:66-191`). Its "unverified" is half settled: `acknowledge` discards the lock's verdict (`purge.rs:78`). The single set delete is safe because the sweep holds the turn row (`tc/sql/maintenance_lock_head.sql`, `FOR NO KEY UPDATE NOWAIT`). unverified: that every command that writes a pin takes that row first; `tc/pins.rs:180-227` settles it.
- **K10.** `share_host.sql` is `FOR SHARE`, `lock_host.sql` `FOR UPDATE`, the beat `FOR NO KEY UPDATE` (`rn/sql/runner/heartbeat_with_transition_history.sql:6`).
- **K11.** The clear runs on every beat (`rn/heartbeat/parked.rs:55-60`). The index is at `schema/20261108123650_thread_threads.sql:23-24`, not `:22-23`. `choice::record` has only test callers (`rustd/crates/daemon/afd_runner/tests/integration_capacity/choice.rs:72,104`).

### 2f. Grade of section 6 (the old scan's C1–C17)

| item | area file's grade | my check |
|---|---|---|
| C1 | verified, lands as K1 | Count holds. The scan's flag gate was dropped and the skip test changed for a weaker one (K1 above) |
| C2 | verified, 12 per save | Holds: 6 in Begin, 6 in Commit |
| C2b | not taken | Reasonable; not re-derived |
| C3a, C3b | verified, lands in KS3 and KS1 | C3b needs no new table: `lock_turn.sql` can return the head for a run that is not an answer. Routing it to KS1 adds a dependency the scan did not have |
| C3c | objection rejected | Holds; `issue.sql:26-88` is the proof |
| C4 | 23 per page, not 20 | Holds. Also missed: the `accept` pair, and one statement misnamed (K5 above) |
| C5 | verified item by item | Sampled: `pending`, `ready_count`, the two plan re-reads and the empty `pages_allocate` hold |
| C6 | 49 → 25, then 9 | Holds only with K2 + KS3 + K3 + K4 |
| C7 | verified | Holds |
| C8 | verified, three assertions | Undercounted (KS6 above) |
| C9 | verified | Not rechecked |
| C10 | verified, incomplete | Holds, and still incomplete: `action_group_id` (KS5 above) |
| C11 | undercounted | 10 files holds; 18 and 41 not rerun |
| C12 | verified | Holds standalone in the scan's form; the "`fleet_id` goes" form needs KS1 |
| C13 | corrected | Holds; snapshot uses confirm it |
| C14, C15 | verified | Hold |
| C16 | verified, widened to tasks | Narrow it back: `head_swap` is HOT-eligible today; the scan's cheaper alternative and its one risk were not carried forward; the task widening is rejected (2a) |
| C17 | verified | Holds |

## 3. UUIDv7 and FK table checks

**FK table (`K_checkpoints.md:94-118`): 23 of 23 rows checked against the schema files. No wrong target or delete action.**
- Rows 1–16 against `schema/20261122090100_runner_checkpoint_bases.sql:8`, `…090200_runner_checkpoints.sql:6,8,9,51-56,95-100`, `…090300_runner_checkpoint_pages.sql:5-6`, `…090500_runner_checkpoint_objects.sql:8`, `…090600_runner_checkpoint_object_refs.sql:10-15`, `…090700_runner_checkpoint_pins.sql:10`. Both head keys are `ON DELETE SET NULL (column) DEFERRABLE INITIALLY DEFERRED`, as stated.
- Rows 17–23 against `schema/20261108123100_runner_runners.sql:44-45,53`, `20261108123400_runner_history.sql:5`, `20261108125500_runner_decision_calls.sql:21,76,82`, `20261108125600_runner_decision_payloads.sql:14-21,24,26`.
- Small errors: `runner.history.runner_id` is led by three indexes, not two (`runner_history.sql:12-19`). The absent-key list omits `runner.checkpoint_purges.workspace_id`, absent by design (`schema/20261122090400_runner_checkpoint_purges.sql:1-3,6`).
- "Served by" claims sampled and correct: `:81`, `:82`, `:88`, `:90` of the checkpoints slot.

**UUIDv7 table (`K_checkpoints.md:45-82`): 22 of 36 rows checked. Two rows incomplete, none wrong.**
- Minting sites confirmed: `tc/allocation.rs:88-89`, `dc/plan.rs:193,206`, `dc/base.rs:95`, `dt/storage/registration.rs:46`, `tc/pins.rs:81,164`, `dc/pins.rs:44`, `rec/turn/mod.rs:74`, `rn/store.rs:117-118`, `rn/capacity/authority/mod.rs:233`, `rn/heartbeat/mod.rs:239-240`, `rn/admin.rs:68`, `dt/decision/allocate.rs:59-60`.
- TEXT-held identifiers confirmed: `tc/files.rs:56`, `dc/plan.rs:290,298`, `tc/mod.rs:52-54`, `dc/mod.rs:58-60`, `dt/decision/context.rs:78-92`.
- Greps rerun over `rustd/crates/**/*.sql`: `gen_random_uuid`, `uuid_generate`, `uuidv4` zero hits; `uuidv7()` two hits, both in `afd_turns` (`view/sql/insert_turn.sql:6`, `view/sql/insert_access_activity.sql:9`), as stated. Only `DEFAULT` in the runner and checkpoint slots is `runner_runners.sql:47`.
- Incomplete row 1: `runner.history.id`. The area file lists only `afd_runner` minters. `afd_fleet` writes the table too, two rows per chat message (`run/sql/run/insert_run_with_turn.sql:77-82`, and the `audit` step of `run/sql/commit_report.sql`), with ids bound from `afd_fleet`.
- Incomplete row 2: `runner.decision_calls.assessment_key`. It holds a second minted identifier, the action group (KS5 above). The wire type itself carries that identifier as a `String` with a hand-written version 7 pattern (`wire/durable_task/assessment.rs:17-21`), against the house rule that identifiers are read as `Uuid7`.
- Naming note, not an error: identifiers are minted by `af_crypto::entropy::Entropy::uuid7` (`rustd/crates/foundation/af_crypto/src/entropy.rs:124`), which returns `af_core::id::Uuid7`. The shared brief says "minted by `af_core::id`"; the type lives there, the minter does not.
- Not sampled: `rn/silence.rs:79,148`, `rec/capture.rs:55-57`, `tc/guard.rs:176-178`, `dt/storage/mod.rs:82-89`. unverified: the runner's minting site for a decision `operation_id`, and whether the three snapshot columns on `runner.decision_calls` embed identifiers (the area file leaves both open too).

## 4. Missed refactors

1. **Gate the probe on the flag.** One condition at `run/deliver/issue.rs:94`: −12 RT and −6 row locks on every chat assignment today, with no change to `assign_turn_head.sql`. It is the only saving in area K that lands on a live path, and it is not in any AFTER.
2. **Sequence by what runs.** K1 with the gate, the two leak fixes, K8 and K11 pay now. KS1, KS3's turn half, K2, K3 and K5 trim a path that is off in both deploy files. Building them first is the opposite of the owner's YAGNI rule; the area file's suggested order (`K_checkpoints.md:251`) starts with the largest of them.
3. **The no-table fix for the head** (form A in 2a).
4. **`runner.history` takes two rows per chat message from the run path** and has no retention (`schema/20261108123400_runner_history.sql:1`). The area file grades the table "leave, append-only event log" without that fact; the thread area's TS4 removes both rows (`T_thread.md:281-312`).
5. **The answer walk is copied into 8 files** (`K_checkpoints.md:223`) and no proposal folds it, though the chain walk in 10 files gets a function. M265 keeps turns on the fleet's thread, so the walk's `a.thread_id = h.fleet_id` survives it; one SQL function would serve all eight.
6. **A task-scope receipt delete** in the task sweep: the smallest fix for the leak, with no rule change (KS4 above).

## 5. Cross-area conflicts

| with | conflict | evidence |
|---|---|---|
| Thread, TS2 | Two tables for the head. Sign one form of section 2a, never both | `T_thread.md:189-233`; `K_checkpoints.md:296-311` |
| Thread, T12 | Same guard merge as KS3; 27 against 25. Sign one | `T_thread.md:801-848`; `K_checkpoints.md:405-413` |
| Thread, T1 | Same proposal as K1 with the safer skip test. Sign T1's form once | `T_thread.md:428-467`; `K_checkpoints.md:572-577` |
| Thread, T11 | T11 drops `idx_threads_last_runner_id_parked`; K11's new `EXISTS` is "served by" it | `T_thread.md:769-799`; `K_checkpoints.md:996-997` |
| Thread, TS1, TS3, T11 | All reshape `thread.threads`; K4 adds `save_refused_at` to it | `K_checkpoints.md:723` |
| Thread, TS4 | Removes the run rows from `runner.history`, a table the K area grades "leave" | `T_thread.md:281-312`; `K_checkpoints.md:145` |
| Fleet, normalization | F leaves the checkpoint pointer on `fleet.durable_tasks`; KS1 moves it | `F_fleet.md:160`; `K_checkpoints.md:149` |
| Fleet, F3 | F3 writes `checkpoint_cleanup_at` in the transition statement; KS1 moves that column to another row | `F_fleet.md:673`; `dt/waits/sql/transition.sql:4` |
| Fleet, FS1 | Opposite directions on retry keys: FS1 takes them off entity rows, KS4 puts one on | `F_fleet.md:58,236`; `K_checkpoints.md:450-453` |
| M265 §4 | KS2, KS3, K1 and K2 rewrite statements among the 47 that §4 re-keys to `COALESCE(durable_task_id, fleet_id)`. Build them on the re-keyed statements | `M265:85,165`; `tc/sql/lock_run.sql:8-9`; `dc/sql/retention_abandon.sql:6` |
| Identity | None found. `grep` of `I_identity.md` for checkpoint, receipt and runner tables returns one line, a note that `identity.lock_workspace` costs that area nothing, and no proposal that touches area K | `I_identity.md:166` |

Owner rulings reopened by neighbours, noticed while checking the above (theirs to settle, listed so they are not signed by accident): TS1, TS3 and T11 key `thread.threads` by `fleet_id`, against M265's row per task (`M265:165`; already flagged in `T_verdicts.md:11`). FS1 removes `fleet.durable_task_inputs` (`F_fleet.md:162`), against "Keep inputs table (Recommended)" (`M265:346`).
