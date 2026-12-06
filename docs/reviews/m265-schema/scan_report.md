# Schema and statement scan: fleet, thread, run, runner, identity, billing, checkpoints

Dec 06, 2026: 02:51 AM IST (Dec 05, 2026: 09:21 PM UTC). Read-only scan of `main` as
checked out (status clean at `3878295b4`). No database, cargo, make or git was run; every count below is a static
read of the code path and names the lines it comes from.

Shorthand used throughout:

- `fleet/` = `rustd/crates/daemon/afd_fleet/src/`
- `schema/` = `rustd/crates/daemon/afd_db/schema/`
- `runner_cap/` = `rustd/crates/daemon/afd_runner/src/capacity/`
- A **statement** is one SQL statement. A **round trip** is a statement, `BEGIN` or
  `COMMIT`; sqlx sends each as its own network trip.
- A **clock proof** is `fleet/run/turn_checkpoint/sql/fresh_clock.sql`
  (`SELECT clock_timestamp()`), sent alone after a lock to prove the run is still live.

---

## 1. Answer first: the five changes that save the most

| # | Change | Saves | Sign-off item |
|---|---|---|---|
| 1 | **Save an API-only turn in one command** instead of Begin + Commit. No writer pin, no pending plan, one guard. | **49 → 25 round trips per tool step** (−24). Applied with #2 and C3/C5: 49 → about 15. | C6 |
| 2 | **Fold every clock proof into the statement that took the lock**, using the `MATERIALIZED` form the repository already uses (`fleet/run/sql/commit_report.sql:74-77`, `fleet/durable_task/sql/run.sql:24-26`, `fleet/durable_task/sql/lock_durable_task.sql:8-10`). | −12 per turn save, −3 per resume, −5 per pin renew, −5 to −6 per page command. | C2 |
| 3 | **Skip the turn-checkpoint resume when the turn has no head.** `assign_turn_head.sql` already locks and rewrites the turn row; it returns `head_checkpoint_id` for free. | **−12 round trips (−10 statements) on every chat message's first run.** | C1 |
| 4 | **Read history tool calls once per page of turns, not once per turn.** | −(N−1) statements per chat message, N = earlier finished turns read (unbounded by count; only `MESSAGE_BYTES_MAX` stops it). | H1 |
| 5 | **Batch manifest page writes and reads** into one command each. | About −17 round trips per page beyond the first, for file checkpoints. | C4 |

The biggest savings in work rather than statements:

- **T1**: every renewal rewrites all 6 index entries of its `thread.runs` row
  (`schema/20261108123200_thread_runs.sql:53-61`); taking `run_expires_at` out of the
  indexes lets it update in place, as `thread.threads` already does.
- **C16**: every turn checkpoint save rewrites all 12 `thread.turns` index entries,
  because of one partial-index predicate (`thread_turns.sql:110-111`).
- **R2**: inserting N usage lines runs 2N + 4 trigger statements inside Postgres; one
  trigger per statement cuts that to about 4.

One security finding rides along: **R9**, a removed founder keeps workspace access
through `users.tenant_id` (`afd_tenant/src/sql/workspace/authorize_workspace.sql:6`).

What the measured figures got right, and what they missed:

- "23 statements at assignment": my count is **20 + N statements, 26 + N round trips**
  (section 3.1). It matches 23 at N = 3 without `BEGIN`/`COMMIT`.
- "About ten of them a turn-checkpoint check that runs with no checkpoint": confirmed,
  **10 statements + `BEGIN`/`COMMIT`** (`fleet/run/turn_checkpoint/head.rs:26-47`,
  `fleet/run/turn_checkpoint/guard.rs:53-107`), called for every non-task run
  (`fleet/run/deliver/issue.rs:94-103`).
- "One query per earlier finished turn": confirmed at `fleet/run/history.rs:251-254`,
  each on its own pool checkout (`fleet/run/history.rs:206`).
- **Missed: the turn-checkpoint save is the biggest cost of a tool-using chat message.**
  The runner saves a turn checkpoint before every model call after the first
  (`rustd/crates/runner/afr_agent/src/loop/recovery_boundary.rs:199-221,338-344`),
  on by default (`fleet/run/store.rs:81`). An API-only save costs **49 round trips**,
  12 of them clock proofs (section 3.4). A message with three tool calls pays about 150
  round trips in checkpoint saves alone, against 26 + N for its assignment.

---

## 2. Per table (short)

Two read-only reviewers covered the non-checkpoint tables, each claim with its line.
I re-read the lines marked **(checked)**; the rest are theirs, not re-read by me.
Checkpoint tables are in section 4. No table here has a CHECK over a fixed string list;
the one `DEFAULT` is `runner.runners.durable_tasks_enabled DEFAULT true`
(`schema/20261108123100_runner_runners.sql:47`), relied on only by a test insert.

| Table | Findings | Proposals |
|---|---|---|
| `fleet.fleets` | Every column read. `idx_fleets_required_tags_gin` (`:30`) has one reader, which starts from `status` (`select_ledger_candidates.sql:11,15,34`); no index leads with `status`, so every assignment pass reads all active fleets. `idx_fleets_workspace_id_status_id` (`:35`): no reader found (unverified). Stale comment on `uq_fleets_id_workspace_id_tenant_id` (`:27`). | T10 |
| `fleet.durable_tasks` | `tenant_id` (`:5`) written, never read; it exists for the foreign key at `:36-37`. `uq_durable_tasks_id_scope` (`:41`) repeats the primary key as a foreign-key target; keep. Every index has a reader. | T7 |
| `fleet.durable_task_inputs` | `durable_task_item_id` always equals `id`: the only insert binds `$1` to both (`accept/sql/input.sql:1-3`), so two indexes (`:23`, `:29`) repeat the primary key. One input per item, left-joined from items in 4 statements. Retry keys sit in an ordinary row, against SQL-RETRYKEY. | T5, T5b |
| `fleet.durable_task_items` | Every column read. `workspace_id` is not tied to the fleet's workspace; the foreign key is on `fleet_id` alone (`:23-24`). | — |
| `fleet.durable_task_effects` | `source_item_id`, `covered_input_sequence`, `github_repository_id`, `github_installation_id` are written (`effects/sql/insert.sql:1-4`) and never read. | T7 |
| `thread.threads` | `fleet_id` always equals `id` (`ck_threads_id_is_fleet`, `:16`, **checked**) yet has its own index (`:21`, **checked**); about 36 of 51 statements address the thread by `fleet_id`. The schema keeps `run_expires_at` out of every index so renewals update in place (`:26-27`, **checked**). | T3 |
| `thread.turns` | 12 key and index definitions (**checked**). `idx_turns_id_recovering` filters on `next_checkpoint_generation` (`:110-111`, **checked**), so every checkpoint allocation rewrites all of them (C16). `interpreted_at` (`:40`) is the same fact as `plan_digest IS NOT NULL`. `tool_calls` (`:26-27`) copies `thread.items` as JSON. `durable_task_activity` (`:52`) is an unbounded JSON array rewritten whole on every progress update (`durable_task_history.sql:15-37`). `uq_turns_thread_id_sequence` (`:70`) may be unused. | C16, T6, T12 |
| `thread.runs` | **Every renewal rewrites all 6 index entries of its run**: `run_expires_at` is a key of `idx_runs_runner_id_status_run_expires_at` (`:53-54`, **checked**) and sits in the key and predicate of `idx_runs_run_expires_at_unbilled` (`:59-61`, **checked**); `renew_batch.sql:122-123` and `meter_run.sql:59-61` move it. `thread.threads` avoids exactly this; `thread.runs` does not. `durable_task_started_at` (`:39`) is only tested for NULL. `turn_created_at` (`:16-17`) claims a billing reader that does not exist. No `UNIQUE (fleet_id, fencing_token)`. | T1, T7, T8, T11 |
| `thread.items` | All 21 columns read. The "item outlives its run" branch is dead: runs are deleted only with their fleet (`afd_fleet_lifecycle/src/sql/delete_active_runs.sql:3`) or when they hold no items (`fleet/run/unsent/release.sql:9,27`). History reads one turn per statement (H1). | T2, H1 |
| `runner.runners` | A heartbeat every 10 s costs 3 round trips: policy read, a 41-line liveness statement, park clear (`afd_runner/src/heartbeat/policy.rs:75`, `cordon.rs:36`, `parked.rs:54-60`). `share_host.sql` and `lock_host.sql` differ only in the lock clause (**checked**). Every turn checkpoint command holds `FOR SHARE` on the runner row (`guard.rs:63`) for its whole transaction, which blocks the heartbeat's `FOR NO KEY UPDATE` and assignment's `FOR UPDATE`. `capacity/choice.rs:51-60` and `record_choice.sql` have no production caller (**checked**). | R6, R11, R12, R13 |
| `runner.history` | No retention; 2 rows per run (`insert_run_with_turn.sql:78-81`, `commit_report.sql:235-236`). Its page costs 6 round trips with an unbounded `COUNT(*)` (`afd_runner/src/view/store.rs:36-62`). The event-type index (`:18-19`) is probably unused (unverified). | R7, R8 |
| `identity.users`, `identity.memberships` | **Access finding (checked):** `afd_tenant/src/sql/workspace/authorize_workspace.sql:6` admits a caller whose `users.tenant_id` is the workspace's tenant with no membership, and member removal refuses only the last owner (`afd_tenant/src/team/member.rs`, `remove`). A co-owner who removes the founder leaves the founder with access. The reviewer found the same arm in 3 more statements (`link_person.sql:6-8`, `resolve_gate.sql:47`, `person.sql:9`). `memberships.id` repeats `UNIQUE (tenant_id, user_id)` (`:8`). One uncached authorization statement per workspace request (`afd_tenant/src/workspace/mod.rs:107`). | R9 (security), R10 |
| `identity.workspaces`, `identity.tenants` | Every index used. Every report takes a KEY SHARE lock on its workspace through `identity.lock_workspace` (`commit_report.sql:45`). Nothing to change. | — |
| `billing.wallets` | One hot row per tenant: the debit trigger locks it on every usage-line insert (`schema/20261108124600_billing_usage_lines.sql:81-90`). Read once per assignment and once per payer every third renewal frame. | — |
| `billing.usage_lines` | `run_id` is always NULL (`commit_report.sql:117`, `renew_batch.sql:141`) and `work_type` has one value, so the charges page shows an empty run. `turn_id` and `fleet_name` could be NOT NULL. Four `AFTER INSERT` triggers: inserting N lines runs 2N + 4 statements inside Postgres. Every index has a reader; `(fleet_id, turn_id) INCLUDE (charged_nanos)` (`:46-47`) serves the turn-cost reads from the index alone. | R2, R3, R4, R5 |
| `billing.usage_daily`, `billing.runs_daily` | Totals kept by trigger, allowed by the one-fact rule. Neither has a primary key: `fleet_id` is nullable with `NULLS NOT DISTINCT` while its source is NOT NULL. `runs_daily` has one reader and could be a `run_count` column on `usage_daily`. | R1, R4 |

### 2.1 Proposals from the table review

Each line: change · saves · risk.

- **T1.** Index `thread.runs` on `(runner_id, status)` without `run_expires_at`; drop
  `idx_runs_run_expires_at_unbilled` (its one reader is a rare admin delete). · Renewal and
  metering can update in place: 6 index writes fewer per run per renewal. · Low; may also
  want a lower `fillfactor` (unverified).
- **T2.** `thread.items.run_id` NOT NULL with `ON DELETE CASCADE`; delete the dead half of
  `afd_turns/src/view/history/select_tool_call.sql:16-24`. · A dead branch goes. · Low if
  the fleet purge is one transaction (unverified).
- **T3.** Drop `thread.threads.fleet_id`, its index and check; address threads by `id`.
  · One index and one check fewer; primary-key lookups. · Low, mechanical (about 36 files).
- **T5 / T5b.** Drop `durable_task_inputs.durable_task_item_id` and its two indexes; or merge
  inputs into items. · 2 index writes fewer per input; T5b also removes 4 joins and a
  table. · Low / medium.
- **T6.** Drop `thread.turns.interpreted_at`; test `plan_digest IS NOT NULL`. · Low.
- **T7.** Drop write-only columns: `runs.durable_task_started_at`, the 4 effect columns,
  `durable_tasks.tenant_id`. · Row width and parameters. · Check how the effects'
  `request_digest` is built first.
- **T8.** Drop `runs.turn_created_at`; fix its comment. · Small.
- **T10.** Start `select_ledger_candidates.sql` from unsettled turns, not every active
  fleet; then drop indexes that show zero scans. · Assignment cost follows the backlog,
  not the fleet count. · Medium; needs a query plan on dev data.
- **T11.** `UNIQUE (fleet_id, fencing_token)` on `thread.runs`. · A database guarantee for
  run-to-fence. · One more index.
- **T12.** Measure `uq_turns_thread_id_sequence` and the actor index; drop what shows zero
  scans. · Up to 2 index writes per turn insert. · Unverified until measured.
- **R1.** Fold `billing.runs_daily` into `usage_daily` as `run_count`. · One trigger, one
  upsert and one existence check fewer per usage-line insert; the report loses a UNION.
  · Low; relies on a run's first runtime line carrying the run's model.
- **R2.** One per-statement trigger instead of four on `usage_lines`, returning early when
  nothing was inserted. · N − 1 counter upserts and N − 1 fleet reads per N lines; no
  trigger work for renewals that bill nothing. · Owner's call: today's lock order (totals,
  then wallet) rides on trigger names sorting that way (`billing_usage_lines.sql:75`).
- **R3.** Replace `work_type` + `work_id` + the empty `run_id` with one `run_id NOT NULL`.
  · Narrower rows and keys; the charges page shows the run. · A second kind of billable
  work later needs a schema edit.
- **R4.** NOT NULL on `usage_lines.turn_id`, `fleet_name`, and both totals tables'
  `fleet_id`; their unique keys become primary keys. · Correct constraints.
- **R5.** Read the turn cost once (count and sum together) and `activity_counters` once,
  in `commit_report.sql:268-282` and 3 turn-view statements. Same as H3. · Low.
- **R6.** The heartbeat's liveness statement returns the policy columns. · 1 of 3 round
  trips per host every 10 s. · Owner's call: today only the policy read may fail a
  heartbeat (`heartbeat/mod.rs:3-9`).
- **R7.** Drop the `runner.history` event-type index. · One index write per history row.
  · Needs a query plan first.
- **R8.** Fold the history page's existence check into its count (6 → 5). · Owner's call:
  `total` is a public field.
- **R9. Security, owner's call.** Refuse to remove the founder's membership, or drop the
  `users.tenant_id` arm from the 4 statements so membership alone decides access.
- **R10.** Key memberships by `(tenant_id, user_id)`; drop `id`. · Low value.
- **R11.** `FOR KEY SHARE` for the checkpoint guard's host lock (`share_host.sql:12`). ·
  Checkpoint commands stop blocking heartbeats and assignment. · Owner's call: still
  blocks token rotation (`runner_runners.sql:42`); depends on what the guard must freeze.
- **R12.** Delete `capacity/choice.rs:51-60` and `record_choice.sql`; set
  `durable_tasks_enabled` in the test insert and drop the `DEFAULT`. · None.
- **R13 (low).** Pass `lock_host`'s answers into the assignment statements instead of
  re-reading the row; only alongside other edits there.

---

## 3. Hot paths, before and after

### 3.1 Chat message, first run, one model call, no tool call (assignment)

| Step | Statements and source | Now: statements / round trips | After |
|---|---|---|---|
| Select | `select_ledger_candidates.sql` (`fleet/run/assign/ledger.rs:114`); `BEGIN`, `assign_turn_head.sql`, `COMMIT` (`ledger.rs:160-186`) | 2 / 4 | 2 / 4 |
| Money gate | wallet balance (`afd_billing/src/ledger/mod.rs:100` via `fleet/run/start_check/gates.rs:51`). Provider key and price book come from caches (`afd_credential/src/provider/runtime/resolve.rs:43-47`, `fleet/run/pull/mod.rs:258-268`) | 1 / 1 | 1 / 1 |
| Grants | approved grants (`fleet/run/deliver/mod.rs:47-50`) | 1 / 1 | 1 / 1 |
| Issue | `BEGIN`, `lock_issue_scope.sql` (`fleet/durable_task/run.rs:16`), `lock_host.sql` (`runner_cap/mod.rs:174`), `insert_run_with_turn.sql` (`fleet/run/issue/mod.rs:129`), `COMMIT` | 3 / 5 | 3 / 5 |
| Turn resume | guard + `head.sql` + 3 clock proofs (`head.rs:26-47`) | 10 / 12 | **0 / 0** (C1) |
| Finished calls | `select_finished_calls.sql` (`fleet/run/effect/mod.rs:275-290`), run even when `earlier_runs = 0` (`assign_turn_head.sql:138-139`) | 1 / 1 | **0** when no earlier run (H2) |
| History | `select_finished_before.sql` per 100 turns + `select_calls_of.sql` per turn (`history.rs:239-264`) | 1 + N | **2** (H1) |
| Memory | window read (`afd_memory/src/load.rs:54`), +1 names read when other fleets' memories exist (`load.rs:139`) | 1 / 1 | 1 / 1 |
| **Total** | | **20 + N / 26 + N** | **10 / 14** (N ≥ 1) |

### 3.2 Report (end of run)

`BEGIN`, `commit_report.sql`, `COMMIT` (`fleet/run/commit/mod.rs:121-307`): 1 statement,
3 round trips. +1 `load_for_report` when the stream did not keep the run
(`fleet/run/report/mod.rs:95`); +1 `settle_folds.sql` when steers were folded
(`fleet/run/fold.rs:171-174`). A plain chat run's task preparation issues nothing
(`fleet/durable_task/report/mod.rs:51-53`).

`commit_report.sql` is 298 lines with 19 common table expressions. It stays one
statement; trims inside it (H3):

- The turn's cost reads `billing.usage_lines` twice with the same predicate, an `EXISTS`
  and a `SUM` (`commit_report.sql:268-275`). One `count(*), sum(...)` subquery does both.
- `fleet.activity_counters` is read twice for one row (`commit_report.sql:279-282`).
- `fleet.fleets` is joined three times: lock (`:43-47`), `name` for the usage line
  (`:121`), `status` for the answer (`:298`). Read `name` and `status` once in `scope`.

### 3.3 Renewal

Batched per runner frame: `renew_batch.sql` (`fleet/run/renew/batch/frame.rs:93-101`),
plus `select_renewals.sql` when rows are not kept (`frame.rs:31-34`), plus one balance
read per payer when funds are due (`renew/batch/pricing.rs:26`). 1 to 3 statements per
frame whatever the run count; leave.

Task runs fall back to the per-run path (`fleet/run/renew/mod.rs:178-222`): load, balance,
price book read **uncached** (`renew/mod.rs:187` → `fleet/run/usage/mod.rs:85-88`),
`BEGIN`, `lock_cancelled.sql`, `meter_run.sql`, `COMMIT` ≈ 7 round trips. H4: use the
price cache with the run's catalogue version, as the batch path does
(`renew/batch/pricing.rs:85-99`): −1 per task renewal.

### 3.4 Per tool call (chat)

| Piece | Round trips now | After |
|---|---|---|
| Turn checkpoint save, API-only (Begin 26 + Commit 23, 3.5) | 49 | 25 (C6) · about 15 (C6 + C2 + C3 + C5) |
| Tool-detail post: `BEGIN`, `live_run`, `select_served_turns`, `upsert_tool_calls`, `COMMIT` (`fleet/run/tool_detail/store.rs:37-53`) | 5 | 4 (fold `select_served_turns` into the upsert as a common table expression (CTE)) |
| Effect claim, effectful tools only: `BEGIN`, advisory `lock_item`, `select_item_output`, `select_landed`, `insert_item`, `COMMIT` (`fleet/run/effect/mod.rs:219-265`) | 6 | 6 |
| **Per tool step** | **55 to 60** | **about 19 to 25** |

H5 (flag, no count): an effect claim returns its open transaction to the caller
(`Claim::Fresh`, `effect/mod.rs:247-258`) and holds a pooled connection plus an advisory
lock for the whole external effect. Worth a look for pool pressure; not a statement
change.

### 3.5 Turn checkpoint commands (save and restore)

Every turn command opens the same guard (`guard.rs:53-82`): `BEGIN`, `run_scope.sql`,
`lock_scope.sql`, `share_host.sql`, `lock_thread.sql`, `lock_run.sql`, `lock_turn.sql`,
clock proof = **8 round trips before any work**; `commit()` adds a clock proof and
`COMMIT` (`guard.rs:101-107`). File commands add `head`, a clock proof, `plan.sql`,
`pin.sql` and a clock proof (`fleet/run/turn_checkpoint/files.rs:23-66`): **13 before any
work, 3 after**.

| Command | Now (clock proofs) | After C2 + C3 + C5 (+C15) | After C4 / C6 |
|---|---|---|---|
| Begin, API-only, first save (`plan.rs:25-66`, `allocation.rs:12-112`, `pins.rs:74-105`) | 26 (6); +1 `retire_ready` from the third save | 14 | — |
| Commit, API-only (`commit.rs:28-61,205-236`) | 23 (6); +2 when steers were folded | 14 | — |
| **Save, API-only** | **49 (12)** | **28** | **about 15** (C6) |
| Resume, no head (`head.rs:26-33`) | 12 (3) | 10 | **0** (C1) |
| Resume, head present (`head.rs:34-68`) | 15 (3) | 10 | — |
| Read (`restore.rs:18-54`) | 20 (5) | 12 | — |
| Adopt (`restore.rs:69-93`) | 17 (5); `adopt_folds.sql` runs with an empty list (`folds.rs:63-79`) | 9 | — |
| Pin release (`pins.rs:180-198`) | 15 (3) | 10 | — |
| **Restore, API-only, head present** | **67** | **41** | — |
| Pin renew (`pins.rs:180-227`) | 17 (5) | 10 | — |
| Page write, per page (`pages.rs:41-93`) | 20 (6) | 12 | 12 + about 3 per page (C4) |
| Page read, per page (`pages.rs:103-125`) | 17 (5) | 10 | 10 + 1 per page (C4) |

### 3.6 Durable task checkpoint commands

The task guard (`fleet/durable_task/guard.rs:77-120`) runs `run_scope.sql`,
`lock_scope.sql`, `lock_thread.sql`, `run.sql`; `execution::attached` runs
`lock_durable_task.sql` then `read.sql` on the same row (`fleet/durable_task/execution.rs:58-64`);
`checkpoint/guard.rs:43-59` runs `plan.sql` and `pin.sql`. **8 statements plus
`BEGIN`/`COMMIT` before any work.** It proves time with the daemon clock
(`checkpoint/guard.rs:66-67,77`) where the turn guard sends clock proofs; the two
guards disagree on how a deadline is proven.

| Command | Now | After |
|---|---|---|
| Pin renew (`checkpoint/pins.rs:76-145`): guard, `pin_renew.sql`, then `pin.sql` again to read what it just wrote (`pins.rs:129-140`) | 12 | 9 (C3a, C7, C13) |
| Page write, per page (`checkpoint/page.rs:36-80`) | about 12 | batched (C4) |
| Plan create (`checkpoint/plan.rs:31-120`); `pin_insert.sql` then `pin.sql` re-read (`pins.rs:45,66`) | about 20 | −3 (C3a, C7, C13) |
| Task run issue attach (`fleet/durable_task/run.rs:46,87,95,113`): `lock_durable_task` then `read.sql` again | 4 | 3 (C13) |

---

## 4. CHECKPOINTS, for sign-off

### 4.1 What exists

- **Two implementations over one set of tables.** Turn checkpoints:
  `fleet/run/turn_checkpoint/` (39 statement files, 325 lines). Task checkpoints:
  `fleet/durable_task/checkpoint/` (60 statement files, 378 lines). Together 6,547 lines
  of non-test Rust.
- **The recursive parent-chain CTE is copied into 9 statements**: turn `head_object`,
  `objects_scope`, `ready_count`; task `chain_links`, `chain_page`, `chain_pages`,
  `object_ids`, `objects_scope`, `page_read`.
- `operation_replay.sql` (turn) and `plan_replay.sql` (task) are the same `SELECT` on
  `thread.replay_receipts`, one alias apart.

### 4.2 Tables

| Table (file, lines) | What it holds | Findings | Proposal |
|---|---|---|---|
| `runner.checkpoints` (`schema/20261122090200_runner_checkpoints.sql`, 100) | One plan, then one generation, of a turn or a task. 39 columns: 5 turn-only (`:32-36`), 8 task-only (`:38-45`), 13 CHECKs, 7 indexes plus 3 extra UNIQUE keys (`:57-60`) that exist only as composite foreign-key targets. | Two owner shapes in one table, kept honest by `ck_checkpoints_one_owner` and the all-or-none checks (`:61-77`). `page_ids` duplicates `checkpoint_pages` (C9). `covered_fold_sequences` is derivable from `thread.turns.sequence` (C12). The `fleet_id` foreign key (`:8`) and `idx_checkpoints_fleet_id` (`:88`) duplicate the owner cascades: fleet → `thread.threads` (`schema/20261108123650_thread_threads.sql:8`) → `thread.turns` (`schema/20261108125100_thread_turns.sql:61-62`) → checkpoint; fleet → `fleet.durable_tasks` (`schema/20261108125000_fleet_durable_tasks.sql:36-37`) → checkpoint (`:51-52`). | C12 (leave shape, drop the fleet foreign key and its index) |
| `runner.checkpoint_pages` (`…090300`, 36) | One manifest page of a checkpoint or a base; frozen by trigger once written. | Indexes serve every read (`:17-20`). Page order is stored twice: here as `page_number` and on the owner as `page_ids` (C9). | C4, C9 (leave) |
| `runner.checkpoint_objects` (`…090500`, 58) | One sealed object, shared by content within `(workspace, repository)`. | **Turn objects store `repository = 'turn:<turn_id>'`** (`fleet/run/turn_checkpoint/files.rs:56`, used at `objects.rs:97-98,107`): an identifier this system mints, held in `TEXT`, against the identifiers rule in `.orly/LOCAL.md`. `bucket_reference` is one value per store (`fleet/durable_task/storage/mod.rs:57`) written per row; it must outlive config for purges, so keep it. | C10 |
| `runner.checkpoint_object_refs` (`…090600`, 34) | Edge from a checkpoint or a base to an object it needs; append-only. | Indexes serve chain walks, cascades and the orphan sweep (`:19-25`). | Leave |
| `runner.checkpoint_pins` (`…090700`, 35) | Bounded custody of one checkpoint by a writer or a reader. | **The reader cap counts released pins too** (`fleet/run/turn_checkpoint/sql/reader_capacity.sql:1`, checked at `pins.rs:155-163`), so the 65th restore of one checkpoint is refused for life. The `64` names no forcing limit (`.orly/LOCAL.md` "No invented limits"). | C7 |
| `runner.checkpoint_purges` (`…090400`, 17) | Outbox of bucket deletes, written by the objects delete trigger (`…090500:45-56`). | **No statement ever deletes a row**: `purge_complete.sql` only sets `completed_at`; a repository-wide search for `DELETE FROM runner.checkpoint_purges` finds nothing. One row per deleted object, forever. | C8 |
| `runner.checkpoint_bases` (`…090100`, 31) | Task-only verified repository base, shared by the workspace. | `page_ids` duplicates its pages (C9). Two UNIQUE keys (`:21-22`) are foreign-key targets. | Leave |
| `thread.replay_receipts` (`…090800`, 28) | Retry keys for checkpoint allocations and fleet create. | `scope` is `'<workspace>:turn:<turn>:checkpoint'` text (`fleet/run/turn_checkpoint/mod.rs:52-54`), identifiers inside `TEXT`. | C5, C10 |
| `thread.turns` checkpoint columns | `head_checkpoint_id`, `next_checkpoint_generation` (`schema/20261108125100_thread_turns.sql:57-58`) | The head foreign key includes `id` (`runner_checkpoints.sql:94-96`), so a checkpoint delete probes `thread.turns` by primary key; no index missing. | C1 reads the head at assignment |
| `fleet.durable_tasks` checkpoint columns | `checkpoint_id`, `checkpoint_sequence`, `checkpoint_cleanup_at` (`schema/20261108125000_fleet_durable_tasks.sql:47-50`) | Same primary-key trick (`runner_checkpoints.sql:98-100`). | Leave |

### 4.3 Statements

Turn statements, `fleet/run/turn_checkpoint/sql/` (lines in brackets):

| Statement | Does | Proposal |
|---|---|---|
| `fresh_clock` (1) | `SELECT clock_timestamp()` after a lock; sent 3 to 6 times per command | **Delete** (C2) |
| `head` (4) | Locks the turn row `lock_turn` just locked, to read the head | Merge into `lock_turn` (C3b) |
| `head_insert` (2) | Sets `next_checkpoint_generation = 1` once | Merge into `head_allocate` (C5) |
| `head_allocate` (4) | Bumps the generation under compare-and-swap on the head | Absorbs `head_insert` (C5) |
| `head_swap` (3) | Moves the head | Leave |
| `head_object` (15) | One object of the head's chain, to test the key at resume | Leave; chain CTE to a function (C11) |
| `lock_run` (35) | Locks the run, walks answer → asking turn | Share with the task's `run.sql` (34 lines, same walk) (C11) |
| `lock_turn` (5) | Locks the run's turn | Return the head as well (C3b) |
| `operation_replay` (3) | Reads the retry key | Same as task `plan_replay`; fold into an insert-or-read (C5, C11) |
| `operation_insert` (2) | Keeps the retry key | Insert-or-read, `ON CONFLICT DO NOTHING RETURNING` (C5) |
| `abandon_stale` (15) | Abandons other owners' or expired pending plans | Leave |
| `pending` (4) | Proves no pending plan remains | **Delete**: `uq_checkpoints_turn_id_pending` (`runner_checkpoints.sql:84-85`) already refuses a second; map its violation to Conflict (C5) |
| `ready_count` (12) | Counts retained ready generations | Fold into `retire_ready`, which can answer "nothing to retire" (C5) |
| `retire_ready` (29) | Deletes one old unpinned generation | Leave |
| `plan_insert` (9) | Inserts the plan | For API-only, insert it ready (C6) |
| `plan` (9) | Locks and reads the plan; run in every command | Leave; restore variant returns the root (C15) |
| `commit` (4) | Seals the root, sets `ready_at` | Merged into `plan_insert` for API-only (C6) |
| `root` (3) | Re-reads the row `plan` just locked, for the sealed root | Fold into the restore read (C15) |
| `pin_insert` (8) | Writer or reader pin | No writer pin for API-only (C6) |
| `pin` (5), `writer_pin` (7), `reader_pin` (8), `pin_renew` (10), `pin_release` (3) | Pin custody | Leave |
| `reader_capacity` (1) | Counts reader pins, released ones included | Count live pins; name or drop the 64 (C7) |
| `abandon` (3) | Abandons a pending plan | Leave |
| `adopt_folds` (6) | Claims folded steer turns at restore; runs with an empty list | Skip when empty (C5) |
| `validate_folds` (31) | Locks and checks folded steers; already skipped when none (`folds.rs:24-26`) | Leave |
| `objects_scope` (18) | Locks objects in the chain | Share with task `objects_scope` (C11) |
| `refs_insert` (3) | Attaches object refs | Leave |
| `page_write` (1), `page_read` (1) | One page per command | Batch (C4); share with task (C11) |
| `maintenance_candidates` (28), `maintenance_delete` (6), `maintenance_head` (5), `maintenance_lock_head` (1), `maintenance_lock_pins` (1), `maintenance_lock_plans` (9), `maintenance_operations` (11) | Background collection of settled turns' checkpoints | Leave |

Task statements, `fleet/durable_task/checkpoint/sql/`, grouped by command:

| Group | Statements (lines) | Proposal |
|---|---|---|
| Plan create | `plan_replay` (3), `durable_task_target` (1), `parent_base` (3), `abandon_capture` (3), `retire_unfinished_base` (3), `base_existing` (5), `base_selected` (5), `base_insert` (3), `base_pages_allocate` (3), `plan_insert` (22: bumps the task counter, inserts the plan and the receipt in one statement), `pages_allocate` (3), `plan` (14), `live_pin` (5), `pin_replace` (3), `pin_insert` (12), `plan_pin` (4), `pin` (6) | `plan_replay` duplicate (C11); `pin_insert` → `RETURNING` instead of the `pin` re-read (C7); rest leave |
| Pages | `page_read` (11), `page_write` (1), `chain_page` (12), `chain_pages` (13), `chain_links` (13), `pages_complete` (4) | Batch (C4); chain CTE (C11). `chain_page.sql:11` also tests `p.id = ANY(c.page_ids)`, which `p.checkpoint_id IN chain` already implies (C9) |
| Commit | `lock_storage` (1), `pin_live_now` (5), `objects_accept` (9), `objects_complete` (7), `history` (5), `plan_ready` (3), `base_ready` (2), `durable_task_checkpoint` (2), `pin_release` (1) | Leave |
| Objects | `objects_content` (7), `objects_supersede` (8), `objects_insert` (9), `plan_bytes` (2), `objects_attach` (5), `objects_protect` (4), `objects_scope` (19), `descriptors` (4), `object_ids` (27) | `objects_content` runs twice per turn Objects command (`fleet/run/turn_checkpoint/objects.rs:107,118`); use `objects_insert … RETURNING` (C14). `objects_scope` shared (C11) |
| Pins | `pin_renew` (9) | `RETURNING` instead of the `pin` re-read at `checkpoint/pins.rs:136` (C7) |
| Retention and sweep | `retention_durable_tasks` (4), `retention_abandon` (9), `retention_delete` (26), `retention_next` (11), `base_orphans` (4), `base_delete` (3), `orphans` (5), `orphan_lock` (2), `orphan_tombstone` (5), `orphan_delete` (2), `purge_claim` (8), `purge_complete` (2) | `purge_complete` deletes the row (C8); rest leave |
| Key retirement | `lock_workspace` (1), `retire_lock_tasks` (6), `retire_lock_turns` (6), `retire_objects` (1), `retire_checkpoints` (1), `retire_bases` (1) | Leave |

### 4.4 Proposals to sign off

Each line: what changes · gain · risk.

- **C1. Skip resume when the turn has no head.** Return `head_checkpoint_id`,
  `producer` and `resumes_turn_id` from the `stamped` CTE of `assign_turn_head.sql`
  (`:78-93`, the row is already locked at `:71-77`). Call `TurnCheckpoints::resume` only
  when the head is set or the turn is an answer (whose checkpoint sits on the asking
  turn, `lock_run.sql:15-28`). Also skip it when `checkpoint_resume_enabled()` is false
  (`fleet/run/store.rs:71`). · **−12 round trips per chat message's first run.** · Low:
  the assignment bumped the thread fence under the thread lock and committed, so no
  earlier run can publish a head afterwards; a head swap needs the guard's exact fence
  (`guard.rs:68`).
- **C2. Fold clock proofs into the locking statements.** Each statement that takes a lock
  returns `clock_timestamp()` from a `MATERIALIZED` CTE that depends on the locked rows,
  as `commit_report.sql:74-77` does; `TurnRunGuard::fresh` (`guard.rs:85-99`),
  `FileOwner::fresh` (`files.rs:68-76`) and `custody` (`commit.rs:230-236`) check a
  value they already hold. · −12 per save, −3 per resume, −5 per pin renew, −5 to −6 per
  page command. · Low-medium: every folded statement must read the clock after its own lock;
  a plain `SELECT clock_timestamp(), … FOR UPDATE` reads it before the wait.
  - **C2b (owner's call).** Drop the post-guard re-checks instead. Once the guard holds the
    thread and run locks (`lock_thread.sql:5`, `lock_run.sql:13`), no other run can be
    assigned the fleet, so a later wait cannot let a takeover in. · Saves all of C2 and the
    statement text. · Medium: a run whose deadline passes mid-transaction would still
    commit; today it is refused.
- **C3. Shorter guard prologue.**
  - C3a: one statement for `run_scope.sql` + `lock_scope.sql`. The run read takes no lock,
    so the lock order (workspace, fleet, thread, run) is unchanged. Turn guard
    (`guard.rs:119-135`) and task guard (`fleet/durable_task/guard.rs:85-92`). · −1 per
    command. · Low.
  - C3b: `lock_turn.sql` returns `head_checkpoint_id` and `next_checkpoint_generation`
    when the checkpoint turn is the run's turn (every run except an answer's); `head.sql`
    runs only for answers. · −1 per command (−2 with its clock proof). · Low: same row,
    already locked `FOR UPDATE`.
  - C3c (optional): `lock_thread` + `lock_run` in one statement. · −1 per command. ·
    Medium: lock order inside one statement follows the planner, not the text. Not
    recommended without a test that races assignment against a checkpoint command.
- **C4. Batch page writes and page reads.** `TurnCheckpointPageWrite` and
  `TurnCheckpointPageRead` (`fleet/run/turn_checkpoint/store.rs:157-173`) and the task
  page verbs carry several pages, bounded by the frame. A wire change in `af_wire` and the
  runner; nothing is backward compatible before production. · Page write 20 → about 3
  per page after the first; page read 17 → about 1. · Medium: wire and runner change.
- **C5. Begin and Commit trims.** Skip `PAGES_ALLOCATE` with an empty page list
  (`allocation.rs:105-110`, always empty for API-only); receipt insert-or-read replaces
  `operation_replay` + `operation_insert`; `head_insert` folds into `head_allocate`;
  delete `pending.sql` (the unique index enforces it); `ready_count` folds into
  `retire_ready`; Commit builds its answer from the first `Plan::load` plus
  `commit.sql … RETURNING` instead of loading again (`commit.rs:48`); skip `adopt_folds`
  with no folds (`folds.rs:68`). · −5 per save, −1 per adopt. · Low.
- **C6. One-command save for an API-only turn.** A new action does what Begin and Commit do
  for `TurnWorkspace::ApiOnly` in one transaction: allocate the generation, insert the
  plan already sealed and ready, swap the head. No writer pin (custody guards uploads,
  and an API-only save uploads nothing), no pending window, no second guard. Begin and
  Commit stay for file saves. · **49 → 25 round trips per tool step; about 15 with C2, C3
  and C5.** · Medium: new wire action and runner path
  (`rustd/crates/runner/afr_supervisor/src/recovery/turn/capture.rs:22-150`); the API-only
  checks in `plan.rs:69-84` and `commit.rs:63-74` move into it.
- **C7. Pins.** Task `pin_insert` and `pin_renew` use `RETURNING`, as the turn's do,
  instead of re-reading with `pin.sql` (`fleet/durable_task/checkpoint/pins.rs:45,66` and
  `:129,136`). Turn `reader_capacity.sql` counts live pins only
  (`released_at IS NULL`), and the `64` at `pins.rs:161` either names its force or goes.
  · −1 per task pin insert and renew; stops refusing a checkpoint after 64 lifetime
  restores. · Low for `RETURNING`; the cap is a behaviour change for the owner to decide.
- **C8. Purges leave when done.** `purge_complete.sql` deletes the row; drop `completed_at`
  and the partial predicate on `idx_checkpoint_purges_due` (`…090400:14-15`). · Stops
  unbounded growth; one column fewer. · Low: object ids are version-7 identifiers, never
  reused, so the trigger's `ON CONFLICT DO NOTHING` (`…090500:50`) never needed the
  finished row.
- **C9. `page_ids` arrays: leave.** `runner.checkpoints.page_ids` and
  `checkpoint_bases.page_ids` repeat the order `checkpoint_pages.page_number` holds; both
  are written from the same array in one transaction (`pages_allocate.sql`,
  `base_pages_allocate.sql`) and never change (`…090300:22-34`). Deriving them would add
  an aggregate to `plan.sql`, which every command runs. Trim only the redundant
  `p.id = ANY(c.page_ids)` test in `chain_page.sql:11`. · Nothing to gain from removing
  them. · None.
- **C10. Identifiers out of `TEXT` (owner's call).** Turn objects get a `turn_id uuid`
  scope column with `repository` NULL, exactly one of the two set, and the live-content
  unique index covers both; `thread.replay_receipts.scope` splits into typed columns.
  · Rule compliance, no speed. · Medium: touches every object statement's scope predicate
  and the receipt key used by fleet create.
- **C11. One implementation for both owners.** Merge the duplicate statements:
  `operation_replay` / `plan_replay`, turn / task `objects_scope`, `page_write`,
  `page_read`, `pin_release`, `pin_renew`; share one lock-run statement between turn
  `lock_run.sql` and task `run.sql`; replace the 9 copies of the chain CTE with one SQL
  function, as `identity.lock_workspace` is one. · Fewer lines and one meaning per action;
  no round trips by itself. · Medium: the owner checks differ (turn `pin_release.sql`
  checks the owner run and fence; task `pin_release.sql` does not) and must be kept.
- **C12. `runner.checkpoints` shape: leave one table; drop the redundant fleet foreign
  key.** Splitting by owner doubles every child foreign key (pages, refs, pins) or needs a
  parent table, and every read is by primary key. Keep `fleet_id` (the task composite
  foreign key needs it, `:51-52`), but drop `REFERENCES fleet.fleets … ON DELETE CASCADE`
  (`:8`) and `idx_checkpoints_fleet_id` (`:88`); keep `covered_fold_sequences`, which
  records what the runner sealed. · One index write and one foreign-key check fewer per
  plan insert. · Low: both owners already cascade from the fleet.
- **C13. Task row read once.** `lock_durable_task.sql` computes `can_resume` after its lock,
  then the caller keeps only the first column (`fleet/durable_task/execution.rs:59-64`)
  and reads the same row with `read.sql` (`read.rs:30-47`). One statement: `read.sql`
  with `FOR UPDATE OF t` and the `instant` CTE. Applies wherever both run; checked at
  `execution.rs:58-64` and `fleet/durable_task/run.rs:87,113`; the other 10 callers of
  `LOCK_DURABLE_TASK` are unverified. · −1 per task checkpoint command and per task run
  issue. · Low.
- **C14. Objects register reads once.** `matching` runs `objects_content.sql` before and
  after the insert (`objects.rs:107,118`); `objects_insert … RETURNING` plus the first
  read gives the same set. · −1 per Objects command. · Low.
- **C15. Restore reads the root with the plan.** `root.sql` (`root.rs:144`) re-reads the
  row `plan.sql` just locked (`row.rs:50`). A restore-path plan load returns
  `root_nonce` and `root_sealed`; the common `plan.sql` stays lean, since the sealed
  root holds the turn's history. · −1 per Read. · Low.
- **C16. Stop rewriting every `thread.turns` index on each save (owner's call).**
  `head_insert.sql` and `head_allocate.sql` change `next_checkpoint_generation`, which
  the predicate of `idx_turns_id_recovering` names (`thread_turns.sql:110-111`), so
  Postgres cannot update the turn in place and rewrites all 12 key and index entries,
  once per save. Move `head_checkpoint_id` and `next_checkpoint_generation` into a
  per-turn row in the runner schema (say `runner.checkpoint_heads (turn_id primary key,
  head_checkpoint_id, next_generation)`); maintenance pages that table, and
  `thread.turns` loses 2 columns, 1 index and 1 foreign key. · 12 index writes fewer per
  save, and checkpoint state lives with the checkpoints. · Medium: touches `head`,
  `head_insert`, `head_allocate`, `head_swap`, the 4 head-reading `maintenance_*`
  statements, `assign_turn_head.sql:76` and C1. The cheaper alternative, dropping the
  index and finding recovering turns through `runner.checkpoints`, can lose a turn that
  has receipts but no checkpoint row from maintenance.
- **C17. Host lock strength in the turn guard (owner's call).** Same as R11: the guard's
  `FOR SHARE` on `runner.runners` (`guard.rs:63`, `share_host.sql:12`) blocks the
  heartbeat and assignment for the length of every checkpoint command, including the
  49-round-trip save. C2, C3 and C6 shorten that window; `FOR KEY SHARE` would remove
  the conflict with the heartbeat.

---

## 5. Code that becomes dead if the proposals land

| Proposal | Dead or shrinking |
|---|---|
| C1 | The no-head branch of `TurnCheckpoints::resume` (`head.rs:29-33`) stops being reached from assignment. |
| C2 | `fleet/run/turn_checkpoint/sql/fresh_clock.sql`; the round trip inside `TurnRunGuard::fresh` (`guard.rs:85-99`) and in `maintenance.rs:165`; `custody()` in `commit.rs:230-236` becomes a pure check. |
| C3 | `parents()` in `guard.rs:119-135` and the separate `RUN_SCOPE` read in `fleet/durable_task/guard.rs:85-91`; `allocation::head` (`allocation.rs:21-29`) except for answers. |
| C5 | `sql/pending.sql`, `sql/head_insert.sql`, `sql/operation_replay.sql`, `sql/ready_count.sql`; `allocation::initialize_head` (`allocation.rs:12-19`); the second `Plan::load` in `commit.rs:48`. |
| C6 | For API-only saves: the API-only branch of `shape()` (`plan.rs:69-84`), the no-workspace branch of `manifest()` (`commit.rs:63-74`), and the runner's two-command API-only flow in `afr_supervisor/src/recovery/turn/capture.rs`. |
| C7 | The `pin.sql` re-reads at `fleet/durable_task/checkpoint/pins.rs:66,136`. |
| C8 | Column `runner.checkpoint_purges.completed_at`; the `UPDATE` form of `purge_complete.sql`. |
| C11 | `fleet/durable_task/checkpoint/sql/plan_replay.sql`; one of each duplicate pair (`objects_scope`, `page_write`, `page_read`, `pin_release`, `pin_renew`); 8 of the 9 chain CTE copies. |
| C12 | `idx_checkpoints_fleet_id` and the `fleet_id` foreign key on `runner.checkpoints`. |
| C13 | The `lock_durable_task` + `read::on` pair in `execution.rs:58-64` and `durable_task/run.rs:87-113`. |
| C14 | The second `matching` call (`objects.rs:118`). |
| C15 | `fleet/run/turn_checkpoint/sql/root.sql`. |
| H1 | The per-turn `calls_of` loop in `history.rs:251-254`; `select_calls_of.sql` stays for the host-call read (`history_assignment.rs:116-134`). |
| H4 | The uncached `Pricing::load` call in `renew/mod.rs:187`. |

From the table review (section 2.1):

| Proposal | Dead or shrinking |
|---|---|
| C16 | `thread.turns.head_checkpoint_id`, `next_checkpoint_generation`, `idx_turns_id_recovering`, the `fk_turns_head_checkpoint` `ALTER` (`runner_checkpoints.sql:94-96`). |
| T1 | `idx_runs_run_expires_at_unbilled`. |
| T2 | The second half of `afd_turns/src/view/history/select_tool_call.sql:16-24`. |
| T3 | `thread.threads.fleet_id`, `idx_threads_fleet_id`, `ck_threads_id_is_fleet`. |
| T5 | `durable_task_inputs.durable_task_item_id` and its two indexes (`:23`, `:29`). |
| T6 | `thread.turns.interpreted_at`. |
| T7 | `thread.runs.durable_task_started_at`; 4 effect columns; `durable_tasks.tenant_id`. |
| T8 | `thread.runs.turn_created_at`. |
| R1 | `billing.runs_daily` (its schema file, trigger and function) and the `runs` CTE plus UNION in `afd_billing/src/report/sql/aggregates.sql:16-30`. |
| R3 | `billing.usage_lines.work_type`, `work_id` and the always-NULL `run_id` (replaced by one column). |
| R12 | `afd_runner/src/capacity/choice.rs:51-60`, `afd_runner/src/capacity/sql/record_choice.sql`, the `DEFAULT true` at `runner_runners.sql:47`. |
| (copy) | `afd_runner/src/capacity/sql/share_host.sql` folds into `lock_host.sql` with the lock clause as the one difference. |

---

## Not verified

- unverified: the HTTP side of a chat message (accepting the message and inserting the
  turn) was not traced; the measured 36 to 37 includes it, this report does not.
- unverified: section 3.4's per-tool-step figure assumes an API-only fleet, where every
  boundary saves. A sandbox fleet saves only after a call touched files
  (`recovery_boundary.rs:211-218`), and then pays file commands instead.
- unverified: the 10 other `LOCK_DURABLE_TASK` callers in C13.
- Counts are from source, not from `pg_stat_statements`; a run against the local
  integration lane would confirm them.
