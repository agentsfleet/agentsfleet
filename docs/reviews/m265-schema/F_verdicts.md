# F — Fleet, durable tasks, billing, memory: adversary verdicts

Reviewed file: `docs/reviews/m265-schema/F_fleet.md` (FS1–FS5, F1–F16), against this repository at `3878295b4`. Dec 06, 2026.

Static reading only: no git, make, cargo, docker or database was run. Every count below is read from source.
Paths are relative to `rustd/crates/daemon/` unless they name another root; schema files are in `afd_db/schema/`.
RT = round trip. FK = foreign key. PK = primary key. `M265:n` = line n of the active spec
`docs/v2/active/M265_001_P1_API_CLI_DOCS_UI_CHAT_RUNS_BESIDE_ITS_TASKS.md`.

Tally: 2 REOPENS (FS1, the threads half of FS5) · 10 CORRECTED · 10 CONFIRMED · 0 REJECTED. FS5 is split in two rows because its halves get different verdicts.

The three questions the launch asked:

- **FS1 must be REOPENS.** It deletes the table the owner kept by name. It saves **0 round trips that need the merge**: the one round trip FS1 claims beyond F5 is available with both tables kept. What only the merge buys is 1 heap row and 5 index entries per steer, 1 table and 1 deferred FK.
- **FS2's billing is sound**: no double count and no lost line, traced through the unique key, the transition table and the opening-slice probe. Three details are wrong or unstated (definer privilege, the fleet join, a public query parameter).
- **FS5 and M265 §4 do not agree** on `thread.threads`. They share one edit (the CHECK goes) and conflict on the rest: FS5 drops `fleet_id` and points `id` at `fleet.fleets`; §4 keeps `fleet_id` and puts a task's id in `id`.

---

## 1. Verdict table

| ID | title | verdict | corrected saving | one-line reason |
|---|---|---|---|---|
| FS1 | Inputs merge into items, receipts table, cycle goes | **REOPENS** | 0 RT from the merge itself; merge-only: −1 heap row and −5 index entries per steer, −1 table, −1 deferred FK | "Keep inputs table (Recommended)" (`M265:346`, `M265:195`); five costs are missing from the proposal |
| FS2 | `run_id` is the ledger key, one rollup, one trigger | **CORRECTED** | 0 RT; N + 4 → 4 trigger statements holds; −1 table | Money is right. The merged trigger needs definer rights for the counter, the fleet join must stay, and the work-type filter is a public query parameter |
| FS3 | A gate names its grant by id | **CORRECTED** | 0 RT; 6 key predicates → 2 holds; 4 scope predicates and 3 `service`/`kind` readers stay | Two writers and one lookup of `active_grant_id` are missing; one of them raises on a resolved card if moved as described |
| FS4 | One scope rule: `(fleet_id, workspace_id)` FK | **CORRECTED** | −1 RT at 8 verified call sites, none of which needs the schema change | The statement saving and the composite FK are independent; sign them apart. Items are already proved through their task |
| FS5 (threads) | `thread.threads` keeps `id`, drops `fleet_id` | **REOPENS** | none | Contradicts M265 §4 (`M265:84`, `M265:165`): a task row's `id` is a task id and `fleet_id` is its cascade path |
| FS5 (model) | Decision pointer: composite FK replaces the trigger | CONFIRMED | 0 RT; −1 definer function, −1 constraint trigger | The reviewer's open question is settled by the plain FK already on the column |
| F1 | Task run issue: lock inside the statement | **CORRECTED** | −1 RT per task run issue is safe; the second −1, and the −1 per load/control/statements call, are unsafe as written | Folding the read into the locking statement returns checkpoint and effect rows from the snapshot taken before the lock wait |
| F2 | Task guard: four statements become two | CONFIRMED | −2 RT per guard, −1 per `guard::scope` | Lock order survives chained MATERIALIZED steps; must be written against M265 §4's row key |
| F3 | Task settle: one transition statement | **CORRECTED** | 3–4 RT → 1 holds; row versions saved are 0 (1 when waiting), not 1–2 | `cancel.sql` matches no row for a running task, so today writes 1–2 versions, not 2–3 |
| F4 | Per-run renewal: price cache, self-locking `usage_record` | CONFIRMED | −4 RT (platform posture, warm cache); −2 self-managed; −2 per task run report | 11 statements / 13 RT matches source; the cache call it borrows already exists |
| F5 | Task input acceptance: one preflight | **CORRECTED** | 31 → 22 RT holds | The test's `run_scope` count should be 2, not 3; both "unverified" items settle in the proposal's favour |
| F6 | Input receipt returns what it wrote | CONFIRMED | −2 RT per apply-here receipt | 12 statements / 14 RT matches source |
| F7 | Memory load through a definer function | **CORRECTED** | 4–6 RT → 1–2: −3 for a fleet that does not read the workspace (the default), −4 for one that does | The Σ line is one too high; `api_runtime` has no USAGE on schema `memory`, which the function needs |
| F8 | Memory save: one upsert, one fleet lock | CONFIRMED | −N RT per capture of N deltas | N + 8 statements / N + 10 RT matches source |
| F9 | Fleet read drops its transaction and second probe | CONFIRMED | −3 RT per fleet read | 7–8 RT matches source; the dropped probe is the same one FS4 removes, count it once |
| F10 | Gate resolve reads counters once | CONFIRMED | −1 RT per answer that lands a continuation | Both reads verified; unverified: the `stood.rs` half of the BEFORE |
| F11 | `fleets.model_ref` TEXT → `tenant_model_id UUID` | **CORRECTED** | 0 RT; 1 cast and 1 parse go; the catalogue page's cast stays unless its cursor changes | Width is 7 statement files in 3 crates; a refused delete is new public behaviour; the delete rule is order-sensitive on tenant erase |
| F12 | `evidence.run_id` and `call_number` become columns | CONFIRMED | 0 RT; the one text → uuid cast goes | One writer, one reader, verified |
| F13 | Schedule create: one lock statement, one count | **CORRECTED** | −3 RT per keyed create; −1 per person's create, not −2 | `count_for_source` never runs for a person; one statement is missing from the BEFORE; the caps it preserves are the owner's "no invented limits" question |
| F14 | Metering insert: one counter write per statement | **CORRECTED** (minor) | as claimed: −(N − 1) trigger statements and counter versions | The grouped upsert must stay definer, keep the fleet join, and the test function named cannot see the count |
| F15 | `durable_task_inputs`: the item is the key | CONFIRMED | 0 RT; −2 index writes, −1 column | Compatible with "Keep inputs table" and with one item per call (`M265:343`) |
| F16 | `durable_task_person_allowed` flag | CONFIRMED on facts; my call: decline | 0 RT | A derived column on a membership boundary for no round trip; the reviewer says the same |

---

## 2. Detail per non-CONFIRMED proposal

### FS1 — REOPENS ("Keep inputs table (Recommended)")

**The ruling.** `M265:346` records the owner's choice verbatim; `M265:195` builds §6 on it ("keep `fleet.durable_task_inputs`"); the design flow (`M265:56`) and Invariant 5 (`M265:264`) name the table; Files Changed (`M265:91`) edits both schema files in place. The question the owner answered was "messages as turns, or keep the inputs table", so the rejected option was turns, not a merge. FS1 keeps the delivery mechanism and deletes the named table. That still needs the owner to reopen it; it cannot ride in as a refactor.

**BEFORE is accurate.** 12 indexes, 4 refuse triggers, 1 deferred FK and 4 write statements per steer match source (`20261108124900_fleet_durable_task_items.sql:23-38`, `20261108125200_fleet_durable_task_inputs.sql:19-33`, `20261108125000_fleet_durable_tasks.sql:38-41,80-84`; `afd_fleet/src/durable_task/accept/write.rs:43`, `accept/input.rs:88,115,128`).

**What it really saves.**

| claimed | holds? | needs the merge? |
|---|---|---|
| −2 RT per steer | yes, 4 → 2 | **no.** F5 folds cursor + input (−1). The other −1 is one statement with the cursor `UPDATE … RETURNING` and two inserting steps, item then input; the input's FK to its item is checked at statement end, when the item exists. Both tables stay |
| −1 row, −5 index entries per steer | yes | yes. With F15 alone the same steer already drops 2 of the 5 |
| replay 4 probes → 2 | yes | no. It comes from moving receipts out, not from merging inputs |
| person check 3 + 2N → about 2 + N probes | yes | yes |
| −1 table, −1 deferred FK, −2 triggers | yes | yes |

So the merge is worth 0 round trips. It is a storage and constraint simplification.

**Costs the proposal does not state.**

1. `originating_durable_task_item_id` is read on every task read. `afd_fleet/src/durable_task/sql/read.sql:1` selects it, `sql/insert_durable_task.sql:12` writes it, it is the wire field at `af_wire/src/durable_task/context.rs:18`, and the runner uses it as `source_item_id` (`afr_agent/src/loop/publication/mod.rs:247`). Dropping the column puts a probe for the sequence-0 item into every task read, or keeps the fact in a second home. Neither statement file is in FS1's width list, so the width is 17 statement files and one wire type, not 15.
2. Nothing would prove a task has an originator. Today that is `NOT NULL` plus `fk_durable_tasks_item` (`20261108125000_fleet_durable_tasks.sql:6,38-39`). `UNIQUE (durable_task_id, sequence)` proves at most one, not at least one.
3. `sequence = 0` as the originator marker overloads a column whose check today is `sequence > 0` (`20261108125200_fleet_durable_task_inputs.sql:12`).
4. `UNIQUE (item_id, mode)` is weaker than today's rule. An item holds one reply, `queued` or `answered`, enforced by the refuse trigger and by `has_answer` (`afd_fleet/src/durable_task/input_receipt/mod.rs:46`). The new key would admit both modes on one item.
5. It adds a second receipt table beside `thread.replay_receipts`, whose header opens "Every retry key" (`20261122090800_thread_replay_receipts.sql:1`). That is a new abstraction where the build rule asks to extend the existing one. The existing table cannot hold `response_text`, so the trade is real, and it is the owner's to make.
6. The items file must sort after the tasks file: a rename, plus `afd_db/src/migration.rs` and the tests that assert file positions.

**Settled.** The reviewer's "unverified: items that name a task without creating or steering it": none exist. `PreparedItem` has two variants, `New` and `Steer`, and `accept/prepare.rs:25-51` sets `durable_task_id` on both. `durable_task_items.durable_task_id` could be `NOT NULL` today.

**Timing.** M265 §6 rewrites the same files (`plan_digest`, `source_start`/`source_end`, the binding key; `M265:91`), so FS1's BEFORE is stale the day §6 lands.

**Correction.** FS1 is three separable changes. Receipts out of entity rows (the SQL-RETRYKEY fix) and the cycle removal do not touch the ruling. Only the merge does. Put the first two to the owner on their own, and the merge as an explicit reopen with the table above.

### FS2 — CORRECTED (billing sound; three details)

**Statement count verified.** One row trigger and three statement triggers: `20261108124600_billing_usage_lines.sql:51-71,77-97`, `20261108124610_billing_usage_daily.sql:57-59`, `20261108124620_billing_runs_daily.sql:44-46`. N + 4 → 4 holds.

**No double count, no lost line.**

- Key. All three writers bind the run id as `work_id` and leave `run_id` NULL or unlisted (`afd_fleet/src/run/sql/commit_report.sql:116-117`, `renew_batch.sql:140-141`, `afd_billing/src/ledger/sql/insert_lines.sql:3-8`), and `WorkKey` has one variant (`afd_billing/src/biller/mod.rs:36-59`). `(work_type, work_id, kind, seq)` and `(run_id, kind, seq)` therefore admit the same rows.
- Retry. The rollups read the transition table, which leaves out a line the unique key turned away (`20261108124610_billing_usage_daily.sql:26-27`). A repeated insert still adds nothing to the day, the counter or the wallet.
- Run count. The opening slice is one inserted line, so it falls in exactly one `(tenant, day, fleet, model)` group. Both rollups take the day from that line's `created_at` (`billing_usage_daily.sql:37`, `billing_runs_daily.sql:27`), so the day cannot split either. The reviewer's longer argument ("every line takes its model from the run row") is true (`commit_report.sql:117`; `afd_billing/src/ledger/lines.rs:66` binds one model per statement) and not needed.
- A run with no runtime line is not counted today (`commit_report.sql:108`, `billing_runs_daily.sql:30`) and is not counted after. Unchanged.
- Report. Totals stay equal if the run sums become `SUM(run_count) FILTER (WHERE selected)`, replacing the pre-filtered `runs` step (`afd_billing/src/report/sql/aggregates.sql:22,38,50`).
- Constraint. `ck_runs_daily_positive CHECK (run_count > 0)` (`billing_runs_daily.sql:14`) cannot move across as written: a cell holding only model lines has no opening slice. It becomes `run_count >= 0`.

**Corrections.**

1. Privilege. `api_runtime` holds SELECT only on `fleet.activity_counters` (`20261108123000_fleet_activity_counters.sql:12`), which is why today's counter function is SECURITY DEFINER (`billing_usage_lines.sql:52`). "1 trigger function" then means either the rollup and wallet writes start running as the owner too, or the count is 2 functions. Say which. The 4-statement figure holds either way.
2. The grouped counter upsert must keep the join to `fleet.fleets` (a purged fleet's line writes no counter), keep `GREATEST` on `updated_at`, and add `ORDER BY fleet_id`: `renew_batch.sql` inserts lines for many fleets in one statement.
3. The work-type filter is public. `activity_type` is a query parameter (`afd_api_tenant/src/handler/tenant/billing_report/input/mod.rs:67,85,125-131`; `public/openapi.json:9797`). It either stays as a validated no-op or leaves the API with a regenerated OpenAPI file and a docs branch. The charges page's `run_id` (`afd_billing/src/tenant/mod.rs:170`) starts carrying a value: a visible change, and the right one.
4. Test. `pg_stat_get_tuples_updated` reads flushed statistics, so the assertion can run before the count moves. unverified: flush timing on the test database; `pg_stat_get_xact_tuples_updated` inside the transaction avoids the question.
5. Width. `afd_billing/tests/report/{rollup,reconcile,plans,fixture}.rs` name the dropped columns and constraint names.

### FS3 — CORRECTED

The six key predicates are real (`afd_approval/src/sql/resolve_gate.sql:32-33,71-72`, `afd_approval/src/grant_sql/request_grant.sql:69-70`) and the saving is 0 round trips, as claimed. Four things are missing.

1. **A third lookup that breaks if moved as described.** `cleared_consent` updates gates `WHERE g.active_grant_id = reopened.id` (`request_grant.sql:41-47`). Today that matches only open cards, because a resolved card's link is NULL. With `grant_id` kept on resolved cards it matches them too, and `fleet.approval_gates_guard_update` raises on any update of a resolved row (`20261108122600_fleet_approval_gates.sql:53-64`). A resolved card can hold `connection_consent` (`request_grant.sql:71-72` selects exactly those). The AFTER must add `AND g.resolved_at IS NULL` there. The proposal lists two lookups and omits this one.
2. **A second nulling writer.** Stop also clears the link: `afd_turns/src/view/stop/stop_turn.sql:62`. The proposal names only `resolve_gate.sql:43`. That file is the thread area's.
3. **Conflict inference.** `ON CONFLICT (active_grant_id) DO NOTHING` (`request_grant.sql:58`) must spell the partial index's predicate to match the new unique.
4. **"0 JSON predicates" overstates.** The scope comparisons stay (`request_grant.sql:16-17,73-74`), and three statements still read `service` and `kind` out of `evidence` (`resolve_gate.sql:79-80`, `afd_approval/src/sql/select_gate_by_action.sql:5-6`, `afd_fleet/src/run/sql/history/select_access_asking_turn.sql:7,10`). "With F12, no statement reads a key out of `evidence`" is false for those two keys.

Width: `afd_approval/tests/integration_grant_card_uniqueness.rs:9` names the index and `afd_db/tests/integration_migrate/names.rs:28` names the column. A gain the proposal undersells: `afd_approval/tests/integration_grant_forgery.rs:1-17` exists because a question gate can carry a grant's service in its evidence; a `grant_id` join makes that forgery impossible by construction. Keep the `gate_type` predicate anyway.

unverified: that the planner uses a `WHERE resolved_at IS NULL` partial unique for the open-card join; the schema comment at `fleet_approval_gates.sql:33-34` records a partial index failing here once. The reviewer's `EXPLAIN` assertion settles it and should gate the change.

### FS4 — CORRECTED

**The saving is real and needs no schema change.** The probe runs at 8 verified sites: `afd_approval/src/grant.rs:140`; `afd_fleet/src/durable_task/fetch.rs:35-45`; `afd_http/src/services/schedule/plane.rs:33,45,72,116` (list, one, change, sync: this settles the reviewer's "unverified"); `afd_cron/src/store/create.rs:144` and `store/admit.rs:30`. Each costs one round trip, and the four in `plane.rs` cost a second pool acquire as well (`afd_cron/src/store/owner.rs:23`).

The reviewer's own AFTER statement is `FROM fleet.fleets f LEFT JOIN <child> c ON c.fleet_id = f.id WHERE f.id = $1 AND f.workspace_id = $2`. It reads the workspace from the fleet row and never from the child. So −1 RT per list is available today. The schedule list is simpler still: its documented answer for an absent fleet is an empty list (`afd_api_tenant/src/handler/schedule/read.rs:45-46`), so one `EXISTS` in `afd_cron/src/sql/list_for_fleet.sql` does it.

**The schema half is integrity work with 0 round trips.** Its costs: an 8th index on `fleet.fleets` (7 today, `20261108121900_fleet_fleets.sql:8,22,27,30,32,35,39`), five table edits, and a new column bound by every `fleet.schedules` insert. Sign the two halves separately.

**One row is overstated.** `durable_task_items.workspace_id` is called "copy, unproved". It is proved through the deferred composite FK to its task (`20261108125000_fleet_durable_tasks.sql:81-84`), which chains to the fleet (`:36-37`), for every item that names a task, and every item the code writes names one (`accept/prepare.rs:25-51`).

Checked and fine: the composite FK on `memory.entries` needs no grant for `memory_runtime` on `fleet.fleets`; the single-column FK already there (`20261108124700_memory_entries.sql:6`) works under the same role.

### FS5, threads half — REOPENS (M265_001 §4)

The four cited statements are accurate: `afd_fleet_lifecycle/src/creation/sql/insert.sql:17-19`, `afd_fleet/src/run/sql/shared/assign_thread.sql:15`, `shared/lock_cancelled.sql:3`, `run/sql/meter_run.sql:6`.

The AFTER is `id UUID PRIMARY KEY REFERENCES fleet.fleets(id)` with `fleet_id`, the CHECK and `idx_threads_fleet_id` gone. M265 §4 says the opposite on each point but one:

| | FS5 | M265 §4 |
|---|---|---|
| `ck_threads_id_is_fleet` | goes | goes (`M265:84`) |
| `fleet_id` | goes | stays: a task's row carries "its fleet's `fleet_id`" (`M265:165`); the schema edit lists only the CHECK (`M265:84`) |
| `id` | must be a fleet's id | a task row's `id` is the task's id; `id <> fleet_id` marks it (`M265:165`) |
| cascade | through `id` | through `fleet_id`: "a task's row stays until its fleet is deleted (`thread_threads.sql:8` cascades)" (`M265:165`) |
| `idx_threads_fleet_id` | goes as spare | becomes necessary: N rows per fleet |

FS5's FK would refuse every task row. All four cited statements are on §4's re-key list. Drop this half.

### F1 — CORRECTED

BEFORE verified: `afd_fleet/src/run/issue/mod.rs:98-145`, `afd_fleet/src/durable_task/run.rs:46,87,95,113`; 7–8 statements, 9–10 round trips.

**Safe: the lock fold.** `issue_run.sql` taking the row lock in a MATERIALIZED step and reading the clock in a dependent step is SQL-LOCKCLOCK's shape. −1 RT.

**Unsafe as written: the read fold, and "`read.sql` with `FOR UPDATE OF t` appended"** (`execution.rs:59+67`, `control.rs:83+91`, `statements.rs:46+54`). Under READ COMMITTED a statement that waits for a row lock re-reads the locked row and nothing else. The joined `runner.checkpoints` row and the latest effect come from the snapshot taken before the wait. A caller then decides on a stale `checkpoint_generation` or `publication`; control compares an etag against it (`control.rs:91-93`). `can_resume` also needs the clock read after the lock (`sql/lock_durable_task.sql:8-15`). Today's two statements exist for this reason: the second takes a fresh snapshot.

**Why it has not bitten, and why it will.** Today every locker of a task row first holds the fleet's single thread row, so the wait almost never happens. M265 §4 gives the chat run and the task run different rows. A chat run steering a task and that task's own run then meet on the task row, and the wait becomes ordinary.

**Corrected saving.** −1 RT per task run issue. The second −1 there, and the −1 per load, control and statements call, hold only if the stale columns are proved unused on each path, which the proposal does not do. unverified: whether any path reads only task-row columns; reading each caller's use of the snapshot settles it.

M265 §4 also rewrites `issue_run.sql` ("stops writing" the task id, `M265:165`) and `insert_run_with_turn.sql`. Rebase on it.

### F3 — CORRECTED (minor)

3–4 round trips → 1 holds (`afd_fleet/src/durable_task/report/settle.rs:274-296`, arm at `:127`). The row-version count is overstated. `waits/sql/cancel.sql:2` matches no row for a running task, because wake, accept and control have already cancelled the wait. Today writes 1–2 versions of the task row, not 2–3, so the fold saves 0 versions normally and 1 when the task waits. `cancel.sql` stays for its other callers. M265 §3 and §5 edit the same transition (re-arm on a blocked publisher, the report turn), so rebase.

### F5 — CORRECTED

BEFORE verified line by line: 25 statements, 31 round trips (`bindings/mod.rs:37,40,45`; `accept/mod.rs:61,101-113,115-137`; `accept/commit.rs:30-57`; `accept/input.rs:37-43,88-142`). AFTER 18 / 22 holds.

- Both "unverified" items settle in the proposal's favour. `read::read` passes no scope (`read.rs:17-22`), so no probe runs. `tasks.turns.prepare` does not run for a running task (`accept/input.rs:50-57`).
- The no-lock source read the AFTER needs already exists (`accept/source.rs:41-48`).
- Test correction: `calls_containing("FROM thread.runs\nWHERE id = $1 AND runner_id = $2")` should equal 2, not 3. After the change the statement runs in the preflight guard and the commit guard; the third run was step C, which the proposal removes.
- M265 §6 deletes `accept/sql/plan.sql` (statement 23) and re-keys the binding. Recount after §6.

### F7 — CORRECTED

- **Arithmetic.** The table's own rows sum to 4–6 round trips, not the 5–7 on its Σ line: BEGIN, SET LOCAL ROLE, own entries, shared entries (0–1), COMMIT, names (0–1) (`afd_memory/src/postgres/mod.rs:87-96`, `postgres/read.rs:42-48`, `afd_memory/src/load.rs:136-139`).
- **Saving.** A new fleet is written with both memory flags false (`afd_fleet_lifecycle/src/creation/sql/insert.sql:13`), so the usual load is 4 → 1: −3. The −4 holds only for a fleet granted workspace reads.
- **Unstated schema change.** `api_runtime` has no USAGE on schema `memory` (`20261108120100_roles_and_privileges.sql:36-40`). A function `memory.window(...)` it can call needs that grant, or must live in another schema. The table grant still keeps the table closed, but one of today's two walls goes.
- **Two doors to one table.** Writes stay under the role switch (`afd_memory/src/postgres/write.rs:56,86`). After F7 reads go through a function and writes through a role. The reviewer flags the boundary move as the owner's call; this is the concrete form of it.
- **A further trim it leaves.** The names read fetches every fleet name in the workspace (`afd_memory/src/sql/select_fleet_names.sql`) because `memory_runtime` cannot read `fleet.fleets`. A definer function can return each writer's name itself: 1 statement for readers too.

### F11 — CORRECTED

Facts verified: `20261108121900_fleet_fleets.sql:13`; the casts at `afd_fleet_lifecycle/src/creation/sql/default_model.sql:5` and `afd_credential/src/catalogue/sql/page.sql:2`; the parse at `afd_credential/src/provider/registered/mod.rs:131-138`.

1. **"0 casts" is wrong for the catalogue page.** `page.sql` unions tenant entries with the platform sentinel in one TEXT `reference` column (`:2,12`) and pages on it as text (`:41-42`). That cast is the page's public reference, not the fleet column. It goes only if the page's cursor changes type too. Changing the fleet column removes one cast (`default_model.sql:5`) and the parse.
2. **Width.** Seven statement files in three crates name `model_ref`: `afd_fleet_lifecycle/src/creation/sql/{locked,insert,update}.sql`, `afd_fleet/src/run/sql/select_fleet_with_thread.sql`, `run/sql/run/{assign_turn_head,select_ledger_candidates}.sql`, `afd_turns/src/sql/image_model.sql`; plus 18 Rust files and the public wire fields (`afd_api_wire/src/fleet/output.rs:20`, `fleet/input/mod.rs:37,73`). Two of those statements are ones M265 §4 rewrites (`M265:165`).
3. **A refused delete is new behaviour.** Today `afd_credential/src/provider/entries/sql/delete_entry.sql` deletes an entry a fleet uses. With an FK that delete fails, which needs an error code, a registry row, a problem entry and a docs branch. `SET NULL` is worse than the proposal says: it would move a fleet from a tenant's own key onto the platform's metered model without anyone asking. Agree with refusing.
4. **Delete rule.** unverified: under RESTRICT, and equally under a non-deferrable NO ACTION, a tenant erase passes only if the cascade that removes fleets runs before the one that removes `tenant_models`. From my reading of Postgres that follows constraint creation order, which is right today (`20261108120300` before `20261108121500`) by accident of file order. An integration case erasing a tenant whose fleet uses a tenant model settles it; `DEFERRABLE INITIALLY DEFERRED` removes the dependence.

### F13 — CORRECTED

BEFORE verified (`afd_cron/src/store/create.rs:62-126`, `store/admit.rs:30-65`) with three fixes.

- A statement is missing: `PROVIDER_SCHEDULE_ID_EXISTS` runs when the caller names a key (`admit.rs:56-64`). 0–1 more.
- `select_one` is at `create.rs:153`, not `:151`.
- A person's create saves −1, not −2. `count_for_source` runs only for `Source::Fleet` (`admit.rs:46-47`), so a person's create has one count today and the fold saves nothing there. Only the probe and lock fold applies. −3 per keyed create holds.

**The ruling this proposal walks past.** Statements 4, 5 and 6 (the advisory lock and both counts) exist only to enforce `MAX_SCHEDULES_PER_FLEET = 32` and its half (`afd_cron/src/model.rs:28,36`). The comment beside the constant names no provider, transport, operating system or Postgres limit and no number from the owner (`model.rs:22-27`). By `LOCAL.md`'s test that is an invented limit. If the owner applies the rule, three statements go, which is more than F13 saves, and the count fold is moot. unverified: whether the owner named 32 somewhere outside the code. Put the question first, then build whichever half survives.

### F14 — CORRECTED (minor)

Facts verified; N + 4 is right. The AFTER's `INSERT … SELECT fleet_id, sum(charged_nanos) … GROUP BY fleet_id` omits what the row trigger does today: SECURITY DEFINER (`billing_usage_lines.sql:52`), the join to `fleet.fleets`, and `GREATEST` on `updated_at`. Add `ORDER BY fleet_id` for multi-fleet batches. The test note under FS2 applies here too. F14 drops `run_id` and FS2 keeps `run_id` and drops `work_id`; take one, never F14 then FS2.

### Notes on the confirmed proposals

- **F2.** `guard.rs:77-120` is four statements and `guard::scope` (`:122-130`) two. The fold needs two lock variants, NO KEY UPDATE and SHARE, for `replay_run` (`guard.rs:62-64`). The thread step must lock the run's own row per M265 §4. unverified: which existing test is the "fleet-delete-versus-guard deadlock case"; candidates are `afd_fleet/tests/integration_durable_tasks/controls.rs` and `afd_fleet_lifecycle/tests/integration_purge_refusals.rs`.
- **F4.** Verified against `run/renew/mod.rs:185`, `run/coverage.rs:66-72`, `afd_billing/src/rates.rs:125-143`, `run/usage/mod.rs:56-101`, `run/renew/extend.rs:42-149`, `run/usage/slice.rs:82-83`, `durable_task/usage.rs:27-45`, `run/sql/meter_run.sql:13,19-25`. The cache call exists (`run/renew/batch/pricing.rs:59-79`). `select_run_for_renew.sql` carries no catalogue version today, as the AFTER says. One condition to write into the statement: `usage_record` locking its own row is safe because both callers already hold the run row (`meter_run.sql:18`; unverified for the report path, `run/commit/mod.rs:252-253` settles it).
- **F6.** `input_receipt/mod.rs:32-91` matches. The second `item.sql` read also re-runs the Slack person check (`input_receipt/sql/item.sql:9-10`); the first read ran it in the same transaction, so dropping it loses nothing. `item.sql:4,8` name `plan` and `plan_digest`, which M265 §6 removes.
- **F8.** `afd_fleet/src/run/memory.rs:130-210`, `afd_memory/src/memories.rs:164`, `afd_memory/src/postgres/write.rs:56-89` match. `capture_on` has a second caller that holds no fence (`memories.rs:140-148`); it needs the same lock-first entry.
- **F9.** `afd_fleet_lifecycle/src/creation/read.rs:57-71`, `afd_approval/src/grant.rs:138-150` match.
- **F10.** `afd_approval/src/inbox/resolve/mod.rs:165-166` and `:280` are the two reads. F10 does not edit `resolve_gate.sql`; FS3 does.
- **F12.** `afd_approval/src/request/mod.rs:168-171` writes; `select_access_asking_turn.sql:8-9` reads. The gate page returns `evidence` whole (`afd_approval/src/sql/select_gate_page.sql:4`), so two keys leave a public body. No reader of them in `ui/packages` or `cli/src` (grep for `call_number`).
- **F15.** `accept/sql/input.sql:1-3`; `fleet_durable_task_inputs.sql:23,29`. 14 files name `durable_task_item_id`.
- **F16.** Six callers verified; not on run issue. `M265:203` says a revoked sender's task is "refused at issue, as today", while no issue statement calls the function. Spec wording to fix, whichever way F16 goes.

---

## 3. UUIDv7 and FK table checks

**UUIDv7 table: 43 of 47 rows checked against source. Errors found: 0.**

Minting sites opened and matching: `afd_fleet_lifecycle/src/creation/mod.rs:74-76` and `create.rs:101`; `afd_tenant/src/signup/mod.rs:185,188`; `afd_fleet/src/durable_task/accept/prepare.rs:24,28`; `durable_task/effects/allocate.rs:50,71`; `afd_fleet/src/run/commit/question.rs:60-61`; `afd_approval/src/request/mod.rs:291-292`; `afd_cron/src/store/mod.rs:105-106` and `store/create.rs:58-61,213`; `afd_api_runner/src/handler/runner/trigger.rs:76`, `effect.rs:50-52`, `afd_fleet/src/run/trigger.rs:93-95`; `afd_billing/src/ledger/lines.rs:41-45`; `afd_fleet/src/run/renew/batch/columns.rs:64,70`; `afd_memory/src/postgres/write.rs:61`; `afd_admin/src/model.rs:150`, `decision_revision.rs:25`, `catalogue.rs:284`; `afd_credential/src/provider/activate/mod.rs:296`.

- The two violations stand: `fleets.model_ref` and `evidence -> 'run_id'`.
- The generator grep reproduces: one hit, a test (`afd_db/tests/integration_uuid_text.rs:39`).
- No CHECK enforces version 7, which SQL-ID requires; correct as stated.
- Settled for the reviewer: `schedules.sync_token` is minted by the service plane before the store call (`afd_http/src/services/schedule/plane.rs:57`). unverified: the body of `token`.
- Judgment call, not an error: `schedules.provider_schedule_id` holds the row's own id as text when the caller names no key (`store/create.rs:213`). The reviewer rates it a key. It is a minted identifier in a TEXT column; the owner may read the house rule more strictly.
- Not opened: `inbox/resolve/stood.rs:36-38`, `store/create.rs:37`, the report's minting line for `$14`/`$26`, `fleet.durable_tasks.checkpoint_id` (the checkpoint area's).

**FK table: 30 of 30 rows checked against schema files. Errors found: 1, plus 3 of the reviewer's open items settled.**

- Error: the items row and FS4 call `durable_task_items.workspace_id` unproved. It is proved through `fk_durable_task_items_durable_task_scope` for every item that names a task, and every written item does (see FS4).
- Settled: both daily tables state their no-FK reason (`20261108124610_billing_usage_daily.sql:2-3`, `20261108124620_billing_runs_daily.sql:2-3`).
- Settled: why the decision pointer has a trigger. The comment says it stands in for an FK's lock "without granting UPDATE on immutable revisions". The plain FK already on the same column (`20261108121150_model_decision_revisions.sql:57-60`) shows the check needs no such grant from the writing role, so the composite FK is safe to take.
- Settled: nothing deletes a task or a turn alone. `grep -rnE "DELETE FROM thread\.turns|DELETE FROM fleet\.durable_task|DELETE FROM fleet\.approval_gates"` over non-test source returns nothing. The proposed `gates.turn_id` FK would hold.
- Confirmed as listed: `platform_defaults.source_workspace_id` is unindexed and NO ACTION (`20261108121400_model_platform_defaults.sql:5,13`); `memory.entries.workspace_id` has only a partial index (`20261108124700_memory_entries.sql:26-27`); `triggers.workspace_id` has no FK (`20261124191105_fleet_triggers.sql:19`).
- Not opened: `trg_durable_tasks_purge_effect_target`.

---

## 4. Missed refactors

1. **One-statement steer with both tables kept.** Cursor `UPDATE … RETURNING`, item insert and input insert in one statement. It gets FS1's round-trip saving without touching the ruling.
2. **Extend `thread.replay_receipts` instead of adding a table.** Its header already claims every retry key. It costs an item update on the reply arm, since it has no `response_text`. Put it beside FS1's receipts table as the alternative.
3. **The schedule caps.** Removing them deletes three statements per create (F13).
4. **`durable_task_items.durable_task_id NOT NULL`.** Every writer sets it. The partial index predicate (`fleet_durable_task_items.sql:33-34`) and the "no task yet" case both go. unverified: that M265 §6 keeps one task per item; `M265:343` ("one item per call") suggests so.
5. **A locking statement that reads the clock in its select list.** `afd_fleet/src/durable_task/report/row.sql:5` reads `clock_timestamp()` in the same step as its `FOR UPDATE OF t`. SQL-LOCKCLOCK asks for a dependent MATERIALIZED step. F3 leans on this statement ("the clock is read after the lock") without checking it.
6. **Memory names inside the definer function** (F7): one statement for readers, and the every-fleet-name read goes.
7. **`connector.slack_person_allowed`'s home arm** (`20261108131900_connector_person_links.sql:31-33`) admits a user by tenant without a membership row. M264_001 says every credential honours membership. The identity area raises it as I1; the fleet review calls this function through `fleet.durable_task_person_allowed` in six statements and does not mention it.
8. **`usage_owner.sql` on runs with no task.** unverified: whether a plain run reaches `run/usage/slice.rs:83`; if it does, it pays one round trip to learn it has no task, and the metering statement could say so. Reading the callers of `log_measured` settles it.

---

## 5. Cross-area conflicts

| with | conflict | evidence |
|---|---|---|
| T11, TS3 (thread) | Three keys for `thread.threads`: FS5 keeps `id` and drops `fleet_id`; T11 and TS3 keep `fleet_id` and drop `id`; M265 §4 keeps both. Only M265's is ruled | `F_fleet.md:513-514`; `T_thread.md:235,769`; `M265:84,165` |
| KS4 (checkpoints) | Opposite readings of SQL-RETRYKEY. FS1 moves retry keys off entity rows; KS4 moves them onto `runner.checkpoints` rows and shrinks `thread.replay_receipts`, the table FS1's alternative would extend | `F_fleet.md:58,236`; `K_checkpoints.md:429` |
| TS5 (thread) | TS5 moves `plan` and `plan_digest` to a new table; M265 §6 deletes them; FS1, F5 and F6 count statements that read them | `T_thread.md:316`; `M265:91`; `input_receipt/sql/item.sql:4,8` |
| K7, KS3 (checkpoints) | Both trim the guard and the lock + read pair that F1, F2 and F6 trim. K7 has `lock_durable_task.sql` return task columns and skip `read.sql`, which carries F1's stale-join hazard. One design, not three | `K_checkpoints.md:381,820`; `F_fleet.md:563,616` |
| KS1 (checkpoints) | Moves the checkpoint head off `fleet.durable_tasks` (`checkpoint_id`, `checkpoint_cleanup_at`). F3's transition writes both; `read.sql` reads the head | `K_checkpoints.md:271`; `F_fleet.md:671-673` |
| TS1 (thread) | A `live_run_id` on the thread row changes the run and thread joins F2 and F4 rely on, and is itself a new column against M265 §4 | `T_thread.md:145`; `run/sql/meter_run.sql:6,16` |
| T14 (thread) | Item 1 is F12, with a different column name (`run_id` against `call_run_id`). One change, one name | `T_verdicts.md:312`; `F_fleet.md:1083` |
| TS1, T5, T10 (thread) | They edit the ledger steps of `commit_report.sql` and `renew_batch.sql`; so do FS2, F4 and F14. Order the edits | `T_verdicts.md:314`; `commit_report.sql:109-137` |
| FS3 against thread | FS3 must edit `afd_turns/src/view/stop/stop_turn.sql:62`, a thread-area statement it does not list | this file, FS3 |
| I1, I11 (identity) | They change the home arm of `connector.slack_person_allowed`, which `fleet.durable_task_person_allowed` calls. FS1, F15 and F16 edit that function in the same schema file, and M265 §6 edits it too. F16's flag skips the check I1 tightens | `I_identity.md:170,208,667`; `20261108131900_connector_person_links.sql:31-33,41-68`; `M265:91` |
| I2, I12 (identity) | They remove `person_read` and `member` from the fleet read F9 rewrites. The savings add only if sequenced | `I_verdicts.md:202`; `creation/read.rs:55-73` |
| I10 item 10, I11 (identity) | They edit `resolve_gate.sql:44-47`; FS3 rewrites `:23-39,61-74` of the same statement | `I_identity.md:597`; this file, FS3 |
| I10 item 4, I13 (identity) | I10 names the same cast as F11 (`page.sql:2`). I13 adds an FK from `model.tenant_models` to the vault and removes the lock entry removal takes, while F11 adds an FK into `tenant_models`. Entry removal needs one joint design | `I_verdicts.md:204`; `I_identity.md:765` |
| I5 (identity), raised at `I_verdicts.md:206` | Asked whether F1's reads depend on rows the lock orders. They do; see F1 | this file, F1 |
| F9 against FS4 (inside this area) | Both remove the probe at `afd_approval/src/grant.rs:140`. Count it once | `F_fleet.md:441,973` |
| F14 against FS2 (inside this area) | F14 drops `run_id`; FS2 keeps it and drops `work_id` | `F_fleet.md:324,1169` |
