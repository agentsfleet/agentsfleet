# Schema and statement review: sign-off sheet

Dec 06, 2026: 02:09 PM IST (08:39 UTC). Repository `agentsfleet` at `3878295b4` (main).

Scope: chat messages, turns, items, runs, runners, workspaces, identity, tenants, secrets, checkpoints, fleets, durable tasks, billing and memory.

How this was made:

- Four area reviews were written: `T_thread.md`, `K_checkpoints.md`, `I_identity.md` and `F_fleet.md`.
- Each was then attacked by a Fable 5.2 adversary, giving `T_verdicts.md`, `K_verdicts.md`, `I_verdicts.md` and `F_verdicts.md`.
- All eight live in `review-evidence.json` beside this sheet; `README.md` shows how to print one.
- Every number below is the adversary's corrected number. It is a static count read from source: nothing was run, built or queried.
- A full statement-by-statement table for any proposal is in its area file, at the line named in the "full table" column.

Terms used throughout:

- **RT (round trip):** one statement, one `BEGIN` or one `COMMIT`.
- **FK:** foreign key.
- **HOT (heap-only) update:** an update that writes no index entry.
- **Live:** the path runs in production today. **Off:** it runs only when `resume_from_checkpoint` is true, and that flag is false in both deploy files (`deploy/fly/agentsfleetd-{dev,prod}/agentsfleetd.toml:85`).
- **☠️ my call:** my recommendation. The ☐ boxes are yours.

Nothing here is built. §4 of M265_001, the R9 fix and every checkpoint change stay held until you sign. What you sign becomes the M265_002 spec in PR #896.

---

## 0. Answer first

```
75 proposals checked by the adversaries
  26 CONFIRMED · 42 CORRECTED (numbers or safety fixed) · 7 REOPEN one of your rulings
   4 more carry a part that reopens a ruling · 4 carry a part rejected outright
UUIDv7: every minted id column is uuid; 9 places hold an id as TEXT/JSON or cast it (section 2)
FK: 82 declared foreign keys checked, 0 invalid; 4 should exist, 3 are redundant (section 3)
```

1. **One chat message costs 41 + N + K round trips today.**
   - N is the number of earlier finished turns and K the number of model calls; this assumes one history page.
   - With my calls signed it costs **20** (23 without the memory fix F7; T7, which I decline, would make it 19).
   - Example with N = 30 and K = 4: **75 → 20**.
   - The worst single offender runs on every chat message: a checkpoint resume probe of 12 RT. It runs with the feature switched off (section 6).
2. **The largest refactors worth building:**
   - The usage ledger: N + 4 trigger statements per metering insert become 4, and one table goes.
   - `runner.history` stops duplicating runs: −2 rows per message.
   - A gate names its grant by id instead of JSON text.
   - Identity gets one access rule.
   - A model entry's secret becomes a real foreign key: secret delete goes from 7 RT to 1–4.
   - One guard statement for every checkpoint command: a turn save goes from 49 RT to 25, but that path is off today.
3. **The adversaries found a large refactor the reviews missed.**
   - `thread.threads.resume_context` is written on every report and read by nothing.
   - Every report frame also carries the whole answer twice.
   - It should be deleted (S2).
4. **Four proposals fight over the key of `thread.threads`** (TS1, TS3, T11, FS5).
   - All four contradict your §4 ruling: a row per task, no new column.
   - ☠️ my call: withdraw all four. Fold the one good idea, a shared proof text, into §4 (S1).
5. **Security (R9):**
   - The hole is real, but no product path reaches it at this commit.
   - The adversary found a smaller fix than the three on the table: close only the "claim with no user row" arm, at 0 RT.
   - Option 1 as first drawn reopens your M264_001 ruling (section 4).
6. **Three defects to fix whatever else you sign** (section 8):
   - A durable task's checkpoint retry keys are never deleted.
   - Completed purge rows are never deleted.
   - The 65th restore of one checkpoint is refused for good.
7. **Six invented limits found**, against "no invented limits" (section 9). One of them, the schedule cap of 32 per fleet, costs three statements on every schedule create.

---

## 1. Rulings these proposals would reopen: do not sign by accident

| ruling (yours) | reopened by | what the proposal does | ☠️ my call |
|---|---|---|---|
| M265 §4: a row per task in `thread.threads`, no new column ("why do you need this crap lock_row?") | TS1, TS3, T11 (key half), FS5 (threads half) | key the table by `fleet_id` alone, or by `id → fleet.fleets`, or add `live_run_id` | withdraw all four (S1) |
| M265 §6: `plan` and `plan_digest` are deleted | TS5 | gives them a new table | decline (S8) |
| "Keep inputs table (Recommended)" | FS1 (the merge) | deletes `fleet.durable_task_inputs` | decline the merge; keep its 0-ruling parts (S9) |
| M264_001: "I want all three to be same" | I1 option 1 as drawn, I11's orphan-key arm | gives `agt_t` keys their own access arm; `credential_class.rs:14-21` refuses that mechanically | use the corrected forms (section 4, S14) |
| Oct 20, 2026 (PR #778): two owners racing removal accepted over locking | I5 lock add-on, I14(d) | adds `identity.lock_tenant` as a CTE, which does not close the race under READ COMMITTED anyway | drop the lock; keep I5's −4 RT |
| Nov 08, 2026: Postgres mints the activity receipt's `uuidv7()` (`afd_turns/src/view/activity.rs:96-97`) | T13; I10 asks it again | moves minting to `af_core::id`, +1 RT on every secret create and replace | keep your call; add the missing line in the slot that states the exception (U1) |

---

## 2. UUIDv7: every place that does not adhere

House rule: every minted identifier is a Postgres `uuid` minted by `Entropy::uuid7` and bound as `Uuid7`. `TEXT` holds only external ids, keys and digests. No statement casts an id between the two.

Checked by greps over `rustd/crates/**/*.sql`:

- `gen_random_uuid`, `uuid_generate` and `new_v4` appear in one test only (`afd_db/tests/integration_uuid_text.rs:39`).
- No `CHECK` enforces version 7, and SQL-ID forbids one (`sql.md:193`).
- `Uuid7::parse` refuses any other version at the boundary (`af_core/src/id.rs:274-276`).

The adversaries sampled the rows as follows: T 22/27, K 22/36, I all 24 rows, F 43/47. They found 0 wrong verdicts, two incomplete K rows and five T annotation errors, all folded in below.

```
 #   where                                              what                                           fix                     sign
 U1  thread.turns.id via afd_turns/src/view/sql/         Postgres uuidv7(), not af_core::id;           one comment line in the  ☐
     insert_turn.sql:6 and insert_access_activity.sql:9  your Nov 08 call, but the slot doesn't say so  slot naming the exception
     (3 binders: activity.rs:110, creation/patch.rs:166, memory+cron record_on)
 U2  fleet/run/sql/history/select_access_asking_turn     (g.evidence->>'run_id')::uuid — the ONLY id    F12: call_run_id UUID,   ☐
     .sql:8                                              cast in product statements                     call_number BIGINT
 U3  fleet.fleets.model_ref TEXT                         a tenant_models.id as text, m.id::text at      F11: tenant_model_id     ☐
                                                         creation/sql/default_model.sql:5, parsed back  UUID, deferred FK
 U4  afd_credential/src/catalogue/sql/page.sql:2         e.id::text AS reference — the page's cursor    stays unless the page    ☐
                                                         is text, unioned with a sentinel               cursor changes codec
 U5  runner.checkpoint_objects.repository,               "turn:<uuid>", "api:<fleet uuid>" in TEXT      KS5: scope_id UUID +     ☐
     runner.checkpoints.repository                                                                      repository TEXT (ext.)
 U6  runner.decision_calls.assessment_key                "task/<task>/<gen>/group/<group>/<sha>" with   KS5: action_group_id     ☐
     + wire DecisionAssessment action_group_id           two minted ids inside; action_group_id is a    UUID (Uuid7 on the wire)
     (af_wire durable_task/assessment.rs:17-21)          String with a hand-written v7 regex            equality, no LIKE
 U7  thread.threads.resume_context JSON                  last_turn_id as JSON text — read by nothing    S2: delete the column    ☐
 U8  runner.history.metadata JSON                        run, fleet, turn ids as text, 2 rows/message   S7 (TS4): rows go        ☐
 U9  billing.usage_lines.run_id                          uuid column never written (NULL literal at     S10 (FS2): run_id is     ☐
                                                         commit_report.sql:117, renew_batch.sql:141)    the key, work_* go
```

Ids in TEXT that the rules allow (leave):

- `thread.turns.producer_key`: a retry key. TS6 item 4 stops an unkeyed producer from writing its own id there.
- `thread.turns.actor`: allowed by SQL-ACTOR.
- `thread.replay_receipts.scope`: the shape SQL-RETRYKEY prescribes.
- `fleet.schedules.provider_schedule_id`: holds the row id as text when no key is given. This is a judgment call.
- `approval_gates.action_id`: reused as a turn key.

---

## 3. Foreign keys: is each association valid?

```
area        declared   checked by adversary   invalid   notes
thread         15            15                  0       8 inline unnamed (style only, see TS6)
checkpoints    23            23                  0       runner.history.runner_id led by 3 indexes, not 2
identity       14            14                  0       all inline unnamed; Postgres default names unverified
fleet          30            30                  0       reviewer's one error: items.workspace_id IS proved (via task FK)
total          82            82                  0
```

Keys that should exist, or should go:

| key | state | ☠️ my call | sign |
|---|---|---|---|
| `model.tenant_models → vault.secrets` | missing; a three-lock protocol across two crates stands in for it | add it as `secret_id UUID REFERENCES vault.secrets(id)` (S16) | ☐ |
| `fleet.fleets.model_ref → model.tenant_models` | cannot exist while the column is TEXT | F11, `DEFERRABLE INITIALLY DEFERRED` so tenant erase order cannot bite | ☐ |
| `fleet.triggers (fleet_id, workspace_id) → fleets` | missing; the workspace copy routes every delivery unproved | add it (S12) | ☐ |
| `fleet.approval_gates.turn_id → thread.turns` | missing, no stated reason; it would hold (nothing deletes a turn alone) | add it | ☐ |
| `thread.turns.input_run_id`, `thread.deliveries.turn_id` | missing, no stated reason; safe by invariant | one comment line each (TS6) | ☐ |
| `runner.checkpoints.fleet_id` key and index | redundant with the owner cascades | drop (KS6.1) | ☐ |
| `identity.cli_credentials.tenant_id` | redundant: restates the user's tenant | drop (I9) | ☐ |
| `fleet.durable_task_inputs.durable_task_item_id` | redundant: always equals `id` | drop (F15) | ☐ |
| `runner.checkpoint_bases.workspace_id` cascade | unindexed: a workspace delete scans the table | reorder the unique key to `(workspace_id, id)` (KS6.3) | ☐ |
| `model.platform_models.decision_revision_id` | a definer trigger does a foreign key's job | composite FK on the existing unique key (S13) | ☐ |

---

## 4. SECURITY: R9 (I1), corrected by the adversary

```
authorize_workspace.sql:6    AND (m.id IS NOT NULL OR w.tenant_id = COALESCE(u.tenant_id, $3))
                                  └─ arm A ─────┘    └─ arm B: users row ──┘ └ arm C: claim, no users row
NULL role → Role::Owner (workspace/access.rs:61-63)
```

| arm | who can be in it at `3878295b4` | what it opens |
|---|---|---|
| A, a membership row | the founder (`owner`) and invited members (`member`) | the stored role |
| B, a users row with no membership row | **nobody through a product path.** Sign-up writes the user and the `owner` row in one transaction. Invites bind only `member`. The founder cannot be removed as last owner. Reachable only by SQL or test seeds. | Owner on every workspace route |
| C, no users row and a matching claim | **only someone who holds the identity provider's admin key** (hand-writing `public_metadata.tenant_id`) **or SQL access** | Owner on workspace routes. It has no audit record (`crossing::audit` skips it), reaches the tenant plane through the `tenant_of` fallback, and can mint an `agt_t` key that persists |

The party that can reach arm C can already grant itself `workspace:any` (`docs/AUTH.md:183`). What arm C adds on top is three things: no audit record, the tenant plane, and a lasting `agt_t` key it can mint.

```
                     sign-up   first workspace   closes        reopens                    ☠️
close arm C only     works     works             C (unaudited) M264 Dim 1.2 only          ✔ my call
 (inner-join users, drop $3, delete claimed_account and the fallback at workspace/mod.rs:177)
option 1 corrected   works     works             B and C       M264 Dim 1.2; tenant plane
 (inner joins, no class arm)                                   still grants by home tenant
option 1 as drawn    works     works             B and C       M264 "all three to be same"  ✘
option 2             BREAKS replay unless select_existing.sql is rewritten; arm C stays open          ✘
option 3 (test only) untouched                   nothing       —                            ✘
```

What closing arm C costs:

- 0 RT.
- One test flips: `an_api_key_whose_creator_is_gone_reaches_only_its_own_account` becomes "is refused".
- Every person seed stays valid.

Arm B is then a redundant fact, not a hole. S14 removes it with the identity refactor.

Sign: ☐ close arm C now ☐ option 1 corrected ☐ leave

---

## 5. Structural refactors, largest first

Each one: the BEFORE → AFTER shape and statement sequence, the bloat it removes, the adversary's verdict and corrections, and my call.

### S1. `thread.threads`: one key shape, M265 §4's (resolves TS1, TS3, T11 and FS5)

```
four forms on the table                         id    fleet_id   CHECK id=fleet_id   rows per fleet   ruled?
today                                           PK    FK         yes                 1                —
TS1 / TS3 / T11   fleet_id PK (+live_run_id)    gone  PK         gone                1 only           ✘ reopens §4
FS5               id PK → fleet.fleets          PK    gone       gone                1 only           ✘ reopens §4
M265 §4           id PK, fleet_id FK            PK    FK         gone                1 + one per task ✔ your ruling
```

What survives from TS1 needs no schema change. Today about a dozen statement variants each hand-spell the six-term rule "this run holds its thread". These are `live_run.sql`, `select_live_fence_by_{fleet,run}.sql`, `turns/context/holds.sql`, `web/sql/{holds_thread,thread}.sql`, `durable_task/sql/lock_thread.sql`, `turn_checkpoint/sql/lock_run.sql` and the `locked_thread` steps of `fenced_insert`, `fenced_update`, `renew_batch`, `meter_run` and `commit_report`.

The rule becomes one shared proof text with lock variants, composed the way `run/sql/standing.rs:29-51` already composes `RUN_READ` and `RUN_JUDGED`.

```
before  verb ─► join runs ⋈ threads (fleet, fence, runner, status, two deadlines), spelled per file
after   verb ─► PROOF(lock variant) composed once ─► act            same statements, one text
```

- **Why do it now:** §4 re-keys 47 of the 51 statements that read `thread.threads`, so the re-key lands in one text instead of a dozen.
- **Costs TS1 hid:** the thread's `run_expires_at` is the assignment lease before a run row exists (`assign_turn_head.sql:24,33`). It is also the fair-queue release stamp (`select_ledger_candidates.sql:7,71`) and the free/busy filter that four reads apply without touching `thread.runs`. A pointer column would need a new `released_at` and a probe per candidate.
- **Adversary verdicts:** TS1 REOPENS, TS3 REOPENS, T11's key half REOPENS, FS5's threads half REOPENS.

☠️ my call: withdraw all four schema forms and fold the shared proof text into §4.

Sign: ☐ yes ☐ no

### S2. Delete `thread.threads.resume_context` and the wire's `last_response` (found by the adversary)

```
BEFORE                                                         who
runner report frame  ReportCheckpoint { last_turn_id, last_response = the whole answer }   afr_supervisor/src/report/mod.rs:161-164
  commit_report.sql:212 ($36)        SET resume_context = {last_turn_id, last_response}     every report
  apply_report_notice.sql:9-11       SET resume_context                                     every notice
  renew_batch (every 10 s)           rewrites the thread row, copying the JSON along         every live run
  assign_turn_head.sql:110           reads it → Installed.context_json                      every assignment
  select_fleet_with_thread.sql:6     reads it → Installed.context_json
  Installed.context_json             read by NOTHING (grep: only run/installed.rs itself)
Σ  1 JSONB copy of every answer on the hottest row · the answer sent twice per report frame · 0 readers

AFTER
  column, bind $36, the session step, Installed.context_json, checkpoint_document, ReportCheckpoint.last_response: gone
Σ  0 RT change · the lease row is fixed-width · each report frame carries the answer once
```

- **Bloat removed:** a column that nobody reads is "storage and erasure work with no product behind it" (rule SQL-READER, `sql.md:126-131`).
- **Wire change:** the runner protocol `VERSION` moves in place. §4 already plans v9 → v10, so this rides the same bump.
- **Spec impact:** it changes one line of M265 Dimension 4.1, which says "token, lease, park and resume context" stay separate per row. That wording needs your yes.

☠️ my call: yes, done inside §4.

Sign: ☐ yes ☐ no

### S3. Where the checkpoint head lives: three forms, sign one (TS2 against KS1)

```
today   thread.turns.head_checkpoint_id, next_checkpoint_generation   (on every turn, chat turns too)
        idx_turns_id_recovering (id) WHERE next_checkpoint_generation IS NOT NULL
          └─ its predicate column changes on head_insert and head_allocate ─► those 2 updates can't be HOT
             ─► 24 index entries on a turn's first save, 12 on each later save   (head_swap is HOT already)
        fleet.durable_tasks.checkpoint_id, checkpoint_sequence, checkpoint_cleanup_at  (task side)

        form A  no new table           form B  TS2                    form C  KS1 (+ KS2)
table   none                           runner.turn_heads (turn only)  runner.checkpoint_owners (both)
does    drop idx_turns_id_recovering;  move 2 columns off turns       move turn AND task head
        page maintenance from
        runner.checkpoints by turn_id
index   −1; all 3 head updates HOT     −10 per save                   −12/−24 per save
cost    drop the invented LIMIT 100    +1 probe per candidate on the  task half REJECTED: 3 task
        in maintenance_operations so   EVERY-PULL scan and the wake   writers outside checkpoints
        a turn isn't lost mid-page     probe (select_ledger_candidates (transition, usage_record,
                                       :43,56; select_waiting_work     control) each need a second
                                       :30,49) — a live path pays to   row write; 0 RT saved
                                       save writes on an off path
RT      0                              0                              −1 per Begin, 0 after K2
```

- **Corrections:**
  - `thread.turns` has 36 columns, not 34, and eleven statement files read the head, not seven.
  - KS1's "−5 RT" is mostly KS3's saving.
  - KS1's head key names a column that only exists after KS2.
- **Path:** off today. The saving lands only when you turn resume on.

☠️ my call: **form A**, and only when resume is about to be switched on. Form C only as part of a signed KS2 (S5). Never B and C together.

Sign: ☐ A ☐ B ☐ C ☐ none until resume turns on

### S4. One guard statement for every checkpoint command (KS3, same change as T12)

```
BEFORE  turn guard (tc/guard.rs:53-107)                                RT   lock
  BEGIN                                                                 1
  dt/sql/run_scope.sql            thread.runs                           1
  dt/sql/lock_scope.sql           identity.workspaces, fleet.fleets     1    KEY SHARE ×2
  rn/capacity/sql/share_host.sql  runner.runners                        1    FOR SHARE
  dt/sql/lock_thread.sql          thread.threads                        1    NO KEY UPDATE
  tc/sql/lock_run.sql             thread.runs (+ answer walk)           1    FOR UPDATE
  tc/sql/lock_turn.sql            thread.turns                          1    FOR UPDATE
  tc/sql/fresh_clock.sql          SELECT clock_timestamp()              1
  tc/sql/head.sql                 thread.turns — SAME ROW AGAIN         1    NO KEY UPDATE
  tc/sql/fresh_clock.sql                                                1
  … every later lock followed by another lone fresh_clock …
  COMMIT                                                                1
  Σ  10 RT to open · 7 row locks, one row twice · 12 lone clock reads per API-only save

AFTER
  BEGIN                                                                 1
  guard.sql   workspace, fleet → host → thread → run → task (if any) → turn → clock once, after the last lock   1
  … the command's own statements …
  COMMIT                                                                1
  Σ  2 RT to open · same locks, no row twice · 0 lone clock reads
```

The shape already ships: `dt/decision/sql/issue.sql:26-88` takes six locks in one statement and reads the clock once after them.

```
                          today   after KS3
API-only turn save        49      25        (Begin 26 → 14, Commit 23 → 11)
turn file command         16      5
task command open         7       2         (K7 first makes it 6, so KS3's own share is −4)
```

- **Corrections:**
  - An answer run locks two different turn rows, so the guard walks first and locks both in a fixed order.
  - The host verdict `can_continue()` is Rust in `afd_runner`, so the guard returns the runner columns it reads.
  - T12 lands on 27 because it leaves `head.sql` alone; sign KS3, not both.
  - Build after §4, which edits the same statements.
- **Path:** the turn half is off today. Whether the task half runs in production is unverified; the callers of `rec/capture.rs` and `durable_tasks_enabled` settle it.

☠️ my call: yes, after §4. It is the base every other checkpoint trim lands on.

Sign: ☐ yes ☐ no

### S5. One checkpoint implementation over `owner_id` (KS2)

```
today   tc/ 21 files 3,245 lines · dc/ 21 files 3,302 lines · 99 statement files, 703 lines
        18 verbs written once per owner; parent-chain walk copied into 10 files; answer walk into 8
        drift with no reason: task pin_release checks no run or fence; task deadlines use the daemon clock;
        only the turn locks the host; 2 ready generations for a turn, 3 for a task; pin 2 min vs 30 min
after   owner_id on every checkpoint row · one statement per verb · about 60 statement files (an estimate)
        11 → 7 indexes on runner.checkpoints — only with a both-owner parent table (S3 form C)
```

- **Corrections:** `owner_id ... ON DELETE CASCADE` needs one parent table for both owners. That forces KS1's task half, which S3 rejects. The "60 files", "18 verbs" and "41 pairs" are estimates the adversary could not rerun.
- **Cheaper form with no schema change:**
  - One SQL function `runner.checkpoint_chain(uuid)` replaces the chain walk copied into 10 files.
  - One function replaces the answer walk copied into 8 files. It survives M265, since turns stay on the fleet's thread.
  - The unexplained drift gets fixed: pin_release checks run and fence; deadlines use the database clock.

☠️ my call: build the cheaper form, and hold full KS2. KS2 later first needs three answers from you. Name one retention number or two, one pin lifetime or two, and one wire shape or two.

Sign: ☐ cheaper form ☐ full KS2 ☐ neither

### S6. Retry keys: keep the house rule (KS4, FS1's receipts, SQL-RETRYKEY)

KS4 puts the retry key on the checkpoint row. FS1 moves retry keys off entity rows into a receipts table. The two proposals pull in opposite directions.

SQL-RETRYKEY names KS4's shape as its "Bad" example.

```
BEFORE  turn Begin: operation_replay (1 RT) … operation_insert (1 RT)
        task Plan: plan_replay (1 RT); receipt inside plan_insert
        task scope "<ws>:durable_task:<task>:checkpoint" — NO deleter, NO key  ─► LEAK (defect D1)
AFTER   turn Begin: receipt folded into plan_insert, as dc/sql/plan_insert.sql:21-22 already does   −1 RT
        task sweep: one task-scope delete, twin of tc/sql/maintenance_operations.sql                  leak closed
        thread.replay_receipts stays the one home for retry keys
```

☠️ my call: yes to this rule-keeping form. KS4 as written would change SQL-RETRYKEY, and that rule is yours. The input receipts on items and inputs are a separate rule fix with 0 RT; decide them after M265 §6 rewrites those files (S9).

Sign: ☐ yes ☐ no

### S7. `runner.history` keeps runner events only; runs are read from `thread.runs` (TS4, joined with T10)

```
BEFORE  per chat message (both inside statements, 0 RT)
  insert_run_with_turn.sql:77-82  INSERT runner.history   1 row · 3 index entries · 1 id minted · ids as JSON text
  commit_report.sql:234-237       INSERT runner.history   1 row · 3 index entries · 1 id minted · ids as JSON text
  no retention (runner_history.sql:1) — grows 2 rows per message forever
  per live run per 10 s renewal: 6 index entries rewritten on thread.runs (T10)
    because idx_runs_run_expires_at_unbilled's predicate moves on every renewal
AFTER
  thread.runs + settled_at TIMESTAMPTZ(3), stamped by the report; one new index for the settled arm
  history page = runner events ∪ this runner's runs, merged on (time, id), one statement
  T10's partial index re-keyed on settled_at IS NULL → renewal no longer moves its predicate → HOT
Σ  −2 rows, −2 minted ids, −5 index entries per message · −6 index entries per live run per renewal
```

- **Corrections:** the net saving is −5 index entries, not −6, because the settled arm needs an index. The public runner-history feed changes shape: derived events have no own row id and `metadata` is built, not stored. That needs a branch in the docs repository.
- **T10's own price:** dropping its index outright would make a runner delete walk the runner's whole run history. `settled_at` avoids that walk.
- **Flag:** this is one new column on `thread.runs`. It is not the lock column you refused, but it is a column, so it is yours to say.

☠️ my call: yes, with the docs branch.

Sign: ☐ yes ☐ no

### S8. Durable-task payload off the turn (TS5): decline

After M265 §6 deletes `plan` and `plan_digest`, only two columns are left to move: `durable_task_activity` and `durable_task_activity_sequence`. Moving them means a new table plus a `LEFT JOIN` in 5 viewer statements and `durable_task_history.sql`, and no RT is saved. How often the progress write happens is unverified.

☠️ my call: decline on YAGNI, and re-ask after §6 with a measured progress-write rate.

Sign: ☐ decline ☐ build

### S9. Task intake (FS1): split it into three parts

```
BEFORE  one steer, write part                                   RT   index entries
  sql/insert_item           durable_task_items (new row)        1    5
  sql/lock_durable_task     durable_tasks FOR UPDATE            1
  accept/sql/input_cursor   durable_tasks (same row)            1
  accept/sql/input          durable_task_inputs (new row)       1    4
  Σ  4 RT · 2 rows · 9 index entries
  shape: tasks ⇄ items (cycle, a deferred FK added by ALTER); inputs.id = inputs.durable_task_item_id

part (a)  one-statement steer, BOTH TABLES KEPT        cursor UPDATE … RETURNING, item insert, input insert in
          (missed by the review, found by adversary)   one statement; the input's FK is checked at statement end
                                                       4 → 2 RT (F5 takes one, this the other) · touches no ruling
part (b)  the cycle goes                               costs a probe in EVERY task read (originating_item is read
                                                       by read.sql and the wire), and nothing would prove a task
                                                       has an originator any more
part (c)  inputs merge into items                      0 RT; −1 row and −5 index entries per steer; REOPENS
                                                       "Keep inputs table"; UNIQUE(item_id, mode) is WEAKER than today
```

☠️ my call:

- **(a):** yes, after §6 recounts F5.
- **(b):** no. The cycle costs one deferred FK, and removing it costs a probe on every task read.
- **(c):** no. Your ruling stands, and the merge saves 0 RT.
- **Plus F15:** the input is keyed by its item, saving 2 index writes and 1 column per steer.
- **Plus `NOT NULL`** on `durable_task_items.durable_task_id`, since every writer sets it.

Sign: (a) ☐ (b) ☐ (c) ☐ F15 ☐ NOT NULL ☐

### S10. Usage ledger: `run_id` is the key, one rollup, one trigger (FS2; replaces F14)

```
BEFORE  one INSERT of N usage lines                         RT   statements Postgres runs inside
  INSERT INTO billing.usage_lines (work_type, work_id, run_id=NULL)   1
    trg_usage_lines_bump_budget   (per ROW)  fleet.activity_counters        N
    trg_usage_lines_add_daily     (per stmt) billing.usage_daily            1
    trg_usage_lines_count_runs    (per stmt) billing.runs_daily             1
    trg_usage_lines_debit_wallets (per stmt) billing.wallets                2
  Σ  1 RT · N + 4 trigger statements · 3 derived tables · work_type has ONE value · run_id never written
  charges report: usage_daily ∪ runs_daily — 2 tables

AFTER
  INSERT INTO billing.usage_lines (run_id)                  1
    trg_usage_lines_settle        (per stmt) daily upsert with run_count · grouped counter upsert
                                             (fleet join kept, GREATEST kept, ORDER BY fleet_id) · wallet lock · wallet update   4
  Σ  1 RT · 4 trigger statements whatever N is · 2 derived tables · runs_daily gone
  charges report: usage_daily only
```

**Is the money right?** Yes, by the adversary's trace:

- No double count and no lost line, traced through the unique key, the transition table and the opening-slice probe.
- A run opens in exactly one (day, fleet, model) cell.

Four corrections:

1. **Privilege:** `api_runtime` can only read `fleet.activity_counters`. Either the one function runs as owner (SECURITY DEFINER), or it splits into two.
2. **Check constraint:** `ck_runs_daily_positive` becomes `run_count >= 0`.
3. **Public parameter:** `activity_type` is a public query parameter (`openapi.json:9797`). It leaves the API, with OpenAPI regenerated and a docs branch.
4. **Test:** the test reads `pg_stat_get_xact_tuples_updated`, not the flushed statistics.

☠️ my call: yes, as one definer function.

Sign: ☐ yes ☐ no

### S11. A gate names its grant by id (FS3)

```
BEFORE  resolve_gate.sql:32-33,71-72 and request_grant.sql:69-70 find the grant by
          g.service = gate.evidence->>'service' AND g.grant_type = gate.evidence->>'kind'   — 6 JSON-text predicates
        active_grant_id is an FK only while the card is open; erased on resolve
AFTER   approval_gates.grant_id UUID → integration_grants(id) ON DELETE CASCADE, set once, kept
        UNIQUE (grant_id) WHERE resolved_at IS NULL
        Σ  6 JSON predicates → 2 id predicates · 0 RT change · a forged service in a question gate's
           evidence can no longer match a grant (integration_grant_forgery.rs exists for that today)
```

Corrections, all required:

- Add `AND g.resolved_at IS NULL` to the `cleared_consent` update (`request_grant.sql:41-47`). Without it, a re-request after a revoke raises on a resolved card.
- `stop_turn.sql:62` is a second writer that clears the link.
- `ON CONFLICT` must spell out the partial index's predicate.
- Three statements still read `service` and `kind` out of `evidence`.
- Gate the change on an `EXPLAIN`: a partial index on this column misplanned once (`fleet_approval_gates.sql:33-34`).

☠️ my call: yes.

Sign: ☐ yes ☐ no

### S12. One scope rule for fleet children (FS4): sign the two halves apart

```
statement half (no schema change)          the "is the fleet in this workspace?" probe folds into the read
                                           −1 RT at 8 verified sites: grant page, task list, schedule list/one/
                                           change/sync (afd_http/src/services/schedule/plane.rs:33,45,72,116), cron create, admit
schema half (integrity, 0 RT)              fleets gains UNIQUE (id, workspace_id) — an 8th index;
                                           children take FK (fleet_id, workspace_id) → fleets
```

☠️ my call:

- **Statement half:** yes. Count the `grant.rs:140` probe once; F9 removes the same one.
- **Schema half:** only `fleet.triggers`, whose workspace copy routes every delivery unproved.
- **Durable-task items:** already proved through their task, so nothing to add.

Sign: statement half ☐ triggers FK ☐

### S13. Decision pointer: a composite FK replaces a definer trigger (FS5 model half, CONFIRMED)

```
BEFORE  platform_models.decision_revision_id → decision_revisions(id), deferred
        + SECURITY DEFINER constraint trigger re-reading the row to check the revision is this model's
AFTER   FOREIGN KEY (decision_revision_id, id) → decision_revisions (id, platform_model_id), deferred
        on the existing uq_decision_revisions_id_model; −1 definer function, −1 constraint trigger
```

The open question is settled: the plain foreign key already on that column shows the check needs no extra grant.

☠️ my call: yes.

Sign: ☐ yes ☐ no

### S14. Identity: one access rule (I11 lighter variant, then I12)

```
BEFORE  who may open account T?   users.tenant_id = T  OR  memberships(T, user)  OR  claim = T
        one fact in three homes; 9 statement files + 1 schema function spell the OR; 6 Rust sites read the claim
        a member's fleet verb runs 3 identity statements (authorize, person, member)
AFTER   who may open T?    memberships(T, user)                          — the only grant
        whose account?     users.home_tenant_id UNIQUE                   — a description, never a grant
        Owned { workspace, tenant, user (None on a platform crossing), role }  handed to the handler (I12)
        a fleet read runs 1 identity statement, a write 2, a tenant-plane verb 1 plus its own
```

**Corrections to the full I11:**

- The slot timestamps must move: users go below `…120200`, not swap with tenants.
- The tenant plane still grants by the pointer, so add one join to the owner row in the `tenant_of` resolver (0 RT).
- `select_existing.sql` must key on the home pointer.
- `resolve_gate.sql:47` must be replaced, not removed.
- There are six claim readers, not five.
- 15 person seeds break.
- Erasure flips to deleting the user.
- The **lighter variant** keeps the column, renames it `home_tenant_id` and makes it unique. It avoids the slot reorder and the erasure flip, and gives the same single rule.

**Corrections to I12:**

- `Owned.user` is optional, because a platform crossing has no person.
- The test stub `OneWorkspace` needs real user rows.
- Its savings restate I2 and I4(a); they do not add to them.

**Saving:** −2 RT per fleet read by a member (−1 by the founder), −1 per fleet write by a member, and −1 per invite create.

☠️ my call:

1. Close arm C first (section 4).
2. Then the I11 lighter variant.
3. Then I12.
4. No orphan-key arm.

Sign: ☐ lighter I11 ☐ full I11 ☐ I12 ☐ none

### S15. A model entry's secret becomes a real FK (I13)

```
BEFORE  secret delete (afd_vault/src/delete.rs:97-129)                    RT   lock
  BEGIN                                                                  1
  lock_secret.sql        vault.secrets                                   1    FOR UPDATE
  owning_tenant.sql      identity.workspaces                             1
  lock_entries.sql       model.tenant_models                             1    FOR UPDATE
  lock_selection.sql     model.tenant_models (result discarded)          1    FOR UPDATE
  delete_secret.sql      vault.secrets                                   1
  COMMIT                                                                 1
  Σ  5 statements · 7 RT · a lock order every referrer across two crates must repeat
AFTER  model.tenant_models.secret_id UUID REFERENCES vault.secrets(id)   (conforming to SQL-ONEKEY)
  delete_secret.sql — the FK refuses (SQLSTATE 23503) or allows          1     (+ selection lock if activation
  Σ  1–4 RT · Postgres takes the lock                                          still needs its order: 4 RT)
```

- **Correction:** the reviewer's key on `(workspace_id, key_name)` is a natural key, which is a new exception you would have to grant. The conforming shape is `secret_id`.
- **Saving:** −3 to −6 RT per secret delete.
- **Joint design:** this and F11 touch entry removal together.
- **Unverified:** whether the entry write's lock also guards the secret's content. Reading `afd_credential/src/provider/entries/write.rs:60-170` settles it.

☠️ my call: yes, as `secret_id`.

Sign: ☐ yes ☐ no

### S16. UUIDv7 repairs as one batch (U1–U9)

`fleets.model_ref` becomes `tenant_model_id UUID` (F11). The details:

- 7 statement files in 3 crates and the public wire change.
- Deleting a model entry a fleet uses becomes a refusal. That needs a new error code, a problem entry and a docs branch.
- The key is `DEFERRABLE INITIALLY DEFERRED`.
- The catalogue page's cast stays unless its cursor codec changes.

The rest of the batch is F12, KS5, and the U1 slot comment.

☠️ my call: yes to all, with refuse-on-delete for F11.

Sign: F11 ☐ F12 ☐ KS5 ☐ U1 comment ☐ page cursor codec ☐

### S17. Constraints the schema should state

| item | what | adversary | ☠️ | sign |
|---|---|---|---|---|
| TS6.1 | name all foreign keys | not a defect: 49 of 76 are unnamed schema-wide, and SQL-FKSTATE matches generated names | leave | ☐ |
| TS6.2 | comment lines on the two keys left out | holds | yes | ☐ |
| TS6.4 | unkeyed producer: `producer_key` NULL instead of its own id as text | holds | yes | ☐ |
| TS6.5 | rename `runner.events_refuse_update` | holds | yes | ☐ |
| KS6 | drop the redundant fleet key; reorder the bases unique; delete purges on acknowledgement (D2); comment `owner_run_id`; drop the boolean `DEFAULT` | holds; item 2 waits for KS2 because the slot is at 100 lines | yes | ☐ |
| I14(a) | `UNIQUE` on the user's home tenant | holds | yes (part of S14) | ☐ |
| I14(b) | oauth nonce: natural primary key with the SQL-ID exception stated, not a second unique | corrected | yes | ☐ |
| I14(d) | lock in the last-owner removal | REOPENS Oct 20 | no | ☐ |
| I14(e) | expiry delete for device sessions and nonces | medium: a write on an unauthenticated path | yours | ☐ |
| I14(f) | `thread` missing from three lists in the roles file | holds | yes | ☐ |

---

## 6. One plain chat message, query by query: BEFORE → AFTER

The scenario is a first run with one history page, no secrets and no steer. P is the number of history pages read, N the earlier finished turns and K the model calls.

```
#   step                         statement(s)                                            BEFORE   AFTER  fix         path
--- intake: POST message
1   admit                        turns/sql/admit_one.sql                                 1        1
2   steer facts                  turns/sql/run_facts.sql                                 1        1      (T7 ✘)
--- assignment: runner pull
3   candidates                   select_ledger_candidates.sql                            1        1
4   win the head                 BEGIN · assign_turn_head.sql · COMMIT                   3        3      load-bearing
5   balance                      start_check/gates.rs:51                                 1        1
6   approved grants              afd_gate policy/approved                                1        1
7   issue                        BEGIN · lock_issue_scope · lock_host ·                  5        5
                                 insert_run_with_turn · COMMIT
8   checkpoint resume probe      10 statements, 6 row locks, finds nothing —             12       0      T1+K1 gate  LIVE
                                 RUNS WITH THE FEATURE OFF (deliver/issue.rs:94-103)
9   finished calls               select_finished_calls.sql                               1        0      T6
10  history pages                history.rs:229-267, page after page, no cap             P        P
11  tool calls per turn          select_calls_of.sql, once per finished turn,            N        P      T2 (EXPLAIN)
                                 each on its own pool checkout
12  memory window                BEGIN · SET LOCAL ROLE · read · COMMIT                  4        1      F7
                                 (+1 shared entries, +1 names)
--- run: runner verbs
13  context                      select_run_thread.sql · context/load.sql                2        1      T8
14  fold asks                    assign_inputs.sql before every model call               K        1      T4 (frame)
15  tool records                 BEGIN · live run · served turns · upsert · COMMIT       5        1      T3
--- report
16  report                       BEGIN · commit_report.sql · COMMIT                      3        1      T5
                                                                                        ─────────────
                                 Σ  BEFORE 40 + P + N + K      AFTER 18 + 2P   (20 at P = 1)
                                    one page:  41 + N + K   →  20   (my calls: T7 declined)
                                    without F7 (memory stays 4):                → 23
                                    if T7 is signed too:                        → 19 (22 without F7)
                                    judged host (decision profile): +3 both sides
                                    example N = 30, K = 4:     75  →  20
```

How the bloat grew:

- **Line 8:** a second transaction re-locks six rows to read a column the assignment statement had under lock one RT earlier. It does this even with resume switched off.
- **Line 11:** an N + 1 read that grows with the thread, up to 32 MiB of stored history.
- **Line 12:** a role switch costs two RT around one read.
- **Line 14:** one ask per model call, when an ask is needed only if something waits.
- **Line 15:** a lock, a read, a write and a transaction for what one statement can prove.

Conditions the AFTER column depends on:

- **T3:** the fence refusal moves into SQL. The served-turns join must take a locking read, or a fold committed during the lock wait is dropped.
- **T4:** the "input waits" frame fires for every admit the fold accepts: steers, Slack mentions and M265 report turns. It is a wire change. The after-answer ask stays as the backstop, because the message bus (NATS) holds nothing.
- **T5:** needs one field on `Reported`, the source of the kept row. The task path stays transactional.
- **T7, declined:** it would make a failed best-effort read fail the send, and serialise every sender behind the fleet lock for −1 RT.

Sign the per-message set: ☐ T1+K1 ☐ T2 ☐ T3 ☐ T4 ☐ T5 ☐ T6 ☐ T8 ☐ F7 ☐ T7 (my call: no)

---

## 7. Statement trims: the full list, corrected

Full BEFORE/AFTER tables are in the area files at the line given.

### Live paths (they pay back today)

| ID | path | before → after | verdict | full table | ☠️ | sign |
|---|---|---|---|---|---|---|
| T1+K1 | every chat assignment | 12 RT, 6 locks → 0 | confirmed; use T1's `producer` skip test and add K1's flag gate | T:428, K:553 | yes | ☐ |
| T2 | every chat message | N + P → 2P | corrected (no cap of 100) | T:469 | yes | ☐ |
| T3 | every tool-record post | 5 → 1 | corrected (fence into SQL, locking read) | T:502 | yes, after §4 | ☐ |
| T4 | every run | K → 1 | corrected (trigger scope, wire) | T:537 | yes, in §4's protocol bump | ☐ |
| T5 | every plain chat report | 3 → 1 | corrected (needs one field) | T:566 | yes | ☐ |
| T6 | every first run | 1 → 0 | confirmed | T:596 | yes | ☐ |
| T7 | every steer | 2 → 1 | corrected; medium risk | T:622 | **no** | ☐ |
| T8 | every chat run | 2 → 1, −1 index | confirmed; skip task runs | T:650 | yes | ☐ |
| T9 | every web search or extract | 17 → 8 | confirmed; on §4's list | T:681 | yes, after §4 | ☐ |
| T15 | runner history page | 6 → 1, plus the `list_runners` twin 5 → 1 | confirmed | T:915 | yes | ☐ |
| K11 | every heartbeat of a host with no park | 3 → 2 | confirmed; keeps the parked index (so T11's park half is withdrawn) | K:982 | yes | ☐ |
| F1 | task run issue | −1 (lock fold only) | corrected: the read fold returns stale joined rows after a lock wait | F:563 | lock fold only | ☐ |
| F2 | every task guard | 4 → 2 | confirmed; one design with S4 | F:616 | yes, on §4's key | ☐ |
| F3 | task settle | 3–4 → 1 | corrected (row versions saved 0–1) | F:658 | yes, rebase on M265 §3 and §5 | ☐ |
| F4 | task run renewal | 13 → 9 | confirmed | F:697 | yes | ☐ |
| F5 | task input acceptance | 31 → 22 | corrected (test count) | F:760 | yes, recount after §6 | ☐ |
| F6 | input receipt | 14 → 12 | confirmed | F:841 | yes | ☐ |
| F7 | memory load | 4 → 1 (default fleet) | corrected (needs USAGE on schema `memory`; also return writer names) | F:881 | yes | ☐ |
| F8 | memory save, N deltas | N + 10 → 10 | confirmed | F:920 | yes | ☐ |
| F9 | fleet read | 7–8 → 4–5 | confirmed | F:962 | yes | ☐ |
| F10 | gate answer that lands a continuation | −1 | confirmed | F:1000 | yes | ☐ |
| F13 | schedule create | −3 keyed, −1 by a person | corrected; **the cap of 32 is an invented limit**: drop it and three statements go | F:1103 | drop the cap first | ☐ |
| F15 | per steer | −2 index writes, −1 column | confirmed | F:1193 | yes | ☐ |
| F16 | `durable_task_person_allowed` flag | 0 RT | confirmed facts | F:1228 | **no** | ☐ |
| I2 step A | member fleet verb | −1 | holds; step B waits on I12 | I:259 | yes | ☐ |
| I3 | credential cache | −1 on a hit | confirmed as "do not ship": it delays revocation | I:306 | **no** | ☐ |
| I4(a) | invite create | 11 → 10 | corrected (the mailer's vault read) | I:341 | yes | ☐ |
| I4(b) | tenant-plane verbs | −1 | **rejected**: dissolves the tenant boundary | I:341 | no | ☐ |
| I5 | member remove | 6 → 2 | holds without the lock | I:389 | yes, no lock | ☐ |
| I6 | invite accept | 7 → 4 | confirmed | I:426 | yes | ☐ |
| I7 | workspace create | 3 → 2 | confirmed | I:466 | yes | ☐ |
| I8 | secret delete | −1 | corrected; the no-signature variant drops the tenant predicate | I:499 | yes (superseded by S15 if signed) | ☐ |
| I9 | CLI credential mint | −1 index write, −1 FK check | confirmed | I:540 | yes | ☐ |
| I10 | rule hygiene | 0 RT | corrected; the `{1,63}` bound is invented | I:573 | yes, as corrected | ☐ |
| K10 | host lock strength | 0 RT, fewer lock waits | confirmed | K:949 | yes | ☐ |

### Off paths (checkpoint save and restore, which run only when resume is on)

| ID | path | before → after | verdict | ☠️ | sign |
|---|---|---|---|---|---|
| K2 | API-only turn save | 49 → 9 (needs S4 + K3 + K4), new wire action, runner change | corrected | when resume turns on | ☐ |
| K3 | files path | restore 67 → 19 | corrected: make Adopt retry-safe first | when resume turns on | ☐ |
| K4 | every Commit | −1 (a marker column replaces a JSON walk of every activity turn) | confirmed; **adds `thread.threads.save_refused_at`**, a column on the row §4 adds none to | yours | ☐ |
| K5 | pages in batches | commit with files 121 → 53 | corrected | when resume turns on | ☐ |
| K6 | Objects, Uploads | −1 per batch | confirmed | yes (cheap) | ☐ |
| K7 | task checkpoint save | 89 → 76, or 53 with S4, K4, K5, K6 | corrected (not 50) | yes | ☐ |
| K9 | sweeps | −16 per 4 purges; −(3 + 3P) per due turn | confirmed | yes | ☐ |

---

## 8. Defects found: fix them whatever else you sign

| # | defect | evidence | fix | sign |
|---|---|---|---|---|
| D1 | A durable task's checkpoint retry keys are never deleted. One row per task Plan outlives the task, the fleet and the workspace | written at `dc/sql/plan_insert.sql:21-22`; the only deletes are the turn scope and fleet create | a task-scope delete in the task sweep (S6) | ☐ |
| D2 | Completed purge rows are never deleted, so `runner.checkpoint_purges` grows by one row per object ever purged | `dc/sql/purge_complete.sql` is an `UPDATE`; no `DELETE` exists | `DELETE` on acknowledgement; safe because the object id is never reused and acknowledgement ignores row counts (KS6.4) | ☐ |
| D3 | The 65th restore of one checkpoint is refused, and every redelivery is refused again | `tc/sql/reader_capacity.sql` counts every reader pin with no `released_at` filter; cap 64 at `tc/pins.rs:161-163`; nothing deletes a pin short of its checkpoint | count live pins only, and drop the invented cap (K8) | ☐ |
| D4 | The checkpoint resume probe runs on every chat assignment with the feature off | `run/deliver/issue.rs:94` is not gated on `checkpoint_resume_enabled()` | gate it (T1+K1) | ☐ |
| D5 | A locking statement reads the clock in the same step as its lock | `durable_task/report/row.sql:5` (`FOR UPDATE OF t` beside `clock_timestamp()`), against SQL-LOCKCLOCK | a dependent MATERIALIZED step | ☐ |
| D6 | Spec wording: M265 says a revoked sender's task is "refused at issue, as today", but no issue statement checks it | `M265:203`; F16's caller list | fix the wording in M265 (our PR) | ☐ |

---

## 9. Invented limits found ("No invented limits", LOCAL.md)

| constant | where | what it costs | ☠️ | sign |
|---|---|---|---|---|
| `MAX_SCHEDULES_PER_FLEET = 32` and its half | `afd_cron/src/model.rs:28,36` | an advisory lock plus two counts on every schedule create | drop it | ☐ |
| reader pin cap 64 | `tc/pins.rs:161-163` | D3 | drop it | ☐ |
| `BATCH = 100` maintenance delete | `tc/maintenance.rs:8` | keeps a settled turn a sweep candidate across ticks | drop it (S3 form A needs that) | ☐ |
| 2 ready generations for a turn, 3 for a task | `tc/mod.rs:48`, `dc/mod.rs:73` | two numbers, no forcing limit | name one or keep both, with your reason | ☐ |
| pin lifetime 2 min for a turn, 30 min for a task | `tc/mod.rs:43`, `dc/mod.rs:65` | same | same | ☐ |
| `{1,63}` in the person-link CHECKs and `PERSON_ACTOR_PATTERN` | `afd_connector/src/slack/mod.rs:31` | a size bound with no forcing limit named | name the Slack id limit or drop it | ☐ |

---

## 10. Cross-area conflicts, and how this sheet resolves them

| conflict | resolution here |
|---|---|
| four keys for `thread.threads` (TS1/TS3/T11 against FS5 against M265 §4) | §4 stands (S1) |
| head in `runner.turn_heads` (TS2) or `runner.checkpoint_owners` (KS1) | form A, neither table (S3) |
| guard merge T12 (27) or KS3 (25) | KS3 (S4) |
| resume skip T1 (`producer`) or K1 (`resumes_turn_id`, which can be unset at wake) | T1's test plus K1's flag gate, signed once |
| retry keys onto rows (KS4) or off rows (FS1) | neither: keep SQL-RETRYKEY, fix the leak (S6) |
| T14 item 1 and F12 name the same column two ways | F12's names: `call_run_id`, `call_number` |
| F14 drops `run_id`, FS2 keeps it | FS2 only (S10) |
| T11 drops the park index; K11's new `EXISTS` uses it | keep the index; K11 is signed, T11's park half withdrawn |
| T10 and TS4 both want a marker on `thread.runs` | one column, `settled_at` (S7) |
| F1, F2, K7 and KS3 all trim the task guard | one guard design (S4), returning only task-row columns; reads of joined rows stay separate statements, because they go stale after a lock wait |
| I2/I12 and F9 both remove `person_read` and `member` from the fleet read | sequence them; count the saving once |
| FS3, I10.10 and I11 edit `resolve_gate.sql` | one change, in FS3's PR order |
| I13 and F11 both touch model-entry removal | one joint design |
| I1/I11, FS1, F15, F16 and M265 §6 edit the functions in `connector_person_links.sql` | after §6, in one change |
| T3, T7, T8, T9, F1, F2, F11, KS2, KS3 and K2 rewrite statements on §4's list of 47 | build after §4 |
| a ledger edit order: FS2, F4 and T5/T10 all edit `commit_report.sql` and `renew_batch.sql` | FS2 first, then F4, then T5/T10 |

---

## 11. The target shape if you sign my calls

```
TODAY                                                         AFTER
identity.users.tenant_id  = home AND an owner grant           identity.users.home_tenant_id UNIQUE (a pointer, never a grant)
identity.memberships      = the other grant                   identity.memberships            = the ONLY grant
claim fallback (arm C)    = owner with no person              gone
model.tenant_models.secret_ref ╌name╌▶ vault (3-lock protocol)   model.tenant_models.secret_id ──FK──▶ vault.secrets.id
fleet.fleets.model_ref TEXT ╌▶ tenant_models.id as text        fleet.fleets.tenant_model_id UUID ──FK(deferred)──▶ tenant_models
thread.threads id = fleet_id (CHECK), resume_context JSON      id + fleet_id, a row per fleet and per task (§4), no JSON copy
  "this run holds its thread" spelled in ~12 variants            one proof text with lock variants
thread.runs                                                    + settled_at; renewals HOT
runner.history  runner events + 2 run rows per message         runner events only
fleet.approval_gates ╌evidence JSON╌▶ grants                   grant_id ──FK──▶ integration_grants
                     evidence.run_id as text                   call_run_id UUID, call_number BIGINT
fleet.triggers.workspace_id unproved                           (fleet_id, workspace_id) ──FK──▶ fleets
billing.usage_lines(work_type, work_id, run_id NULL)           usage_lines(run_id)
  → usage_daily + runs_daily, N + 4 trigger statements           → usage_daily(run_count), 4 trigger statements
model.platform_models pointer + definer trigger                composite FK
runner.checkpoints: idx_turns_id_recovering, two walk copies   index gone; chain and answer walks are one function each
  task retry keys leak · purge rows grow · 65th restore fails   swept · deleted on acknowledgement · live pins counted
```

---

## 12. Build order (what becomes M265_002)

```
wave 0  no schema, live path, not on §4's list     T1+K1 gate · T2 · T6 · F7 · F8 · F9 · I2A · I5 · I6 · I7 · I9 · F4
                                                   D1–D3, D5 · invented limits you strike · close arm C (if signed)
wave 1  M265 §4 (held by you)                      + S1 proof text · S2 resume_context · T3 · T4 · T5 · T8 · T9
                                                   F1 lock fold · F2 · S4 guard
wave 2  schema refactors                           S10 ledger · S7 history · S11 gate grant · S12 · S13 · S15/S16 UUIDs
                                                   S14 identity (after the security call)
wave 3  after M265 §6                              S9(a) · F5 recount · F15 · items NOT NULL · S8 re-ask
when resume turns on                               S3 form A · K2 · K3 · K5
```

---

## 13. What no one could settle by reading

- Query plans for T2, T10, T11, TS4, FS3 and KS5. Each needs `EXPLAIN (ANALYZE, BUFFERS)` on seeded rows (SQL-PLAN), and those checks go into the tests.
- Whether the task half of checkpoints runs in production today. The callers of `rec/capture.rs` and `durable_tasks_enabled` settle it.
- Whether the entry write's lock also guards secret content (S15). Reading `afd_credential/src/provider/entries/write.rs:60-170` settles it.
- The order of T12's Commit half, and the per-site binds for the `$n::uuid` annotations.

---

## Sign-off checklist (one line each; details above)

```
SECURITY       ☐ close arm C now        ☐ option 1 corrected       ☐ leave
S1  threads    ☐ withdraw TS1/TS3/T11/FS5 forms, fold proof text into §4
S2  resume_context + last_response deleted (inside §4)         ☐
S3  checkpoint head                     ☐ A   ☐ B   ☐ C   ☐ wait for resume
S4  one guard statement (KS3)           ☐
S5  checkpoint implementation           ☐ cheaper form   ☐ full KS2   ☐ neither
S6  retry keys: rule kept, leak fixed   ☐
S7  runner.history + settled_at + docs  ☐
S8  task payload off turn               ☐ decline   ☐ build
S9  intake                              (a) ☐  (b) ☐  (c) ☐  F15 ☐  NOT NULL ☐
S10 usage ledger (definer, activity_type leaves the API)        ☐
S11 gate → grant by id                  ☐
S12 scope rule                          statement half ☐   triggers FK ☐
S13 decision pointer composite FK       ☐
S14 identity                            ☐ lighter I11   ☐ full I11   ☐ I12
S15 secret FK as secret_id              ☐
S16 UUIDv7 batch                        F11 ☐ F12 ☐ KS5 ☐ U1 ☐ cursor ☐
S17 constraints                         per row in S17
§6  per-message trims                   T1+K1 ☐ T2 ☐ T3 ☐ T4 ☐ T5 ☐ T6 ☐ T8 ☐ F7 ☐ T7 ☐
§7  trims                               per row in §7
§8  defects D1–D6                       ☐ all   or per row
§9  invented limits                     per row in §9
§12 build order as M265_002 in PR #896  ☐
```
