# M265 schema, SQL, and Rust code: second review

Dec 06, 2026: 04:45 PM IST (11:15 UTC). Branch `docs/m258-5-7-drill-evidence` at `6e02193fb` (after M265_001 §1 to §3 and `main` merge).

Times use India Standard Time (IST) with Coordinated Universal Time (UTC) in brackets.
This review checks every item in `docs/reviews/m265-schema/SIGNOFF.md` against source at `6e02193fb`.
It also audits schema normalization, authentication, chat, billing, checkpoints, restore, and Rust performance end to end.

## 0. Answer first

```text
Reviewed: 55 schema files (53 tables), 76 declared foreign keys, all SIGNOFF.md items, M265_001 §1-§3
Disagreements with SIGNOFF.md: 11 (2 broken fixes, 1 wrong live/off split, 1 wrong FK count, 7 corrections)
New findings beyond SIGNOFF.md: 13 (3 §1-§3 code defects fixed in this PR, 10 schema/SQL/Rust improvements)
```

Three core findings from `SIGNOFF.md` need fixes before M265_002 starts, alongside two new gaps:

1. **Durable task checkpoints run live in production today.**
   `afr_agent/src/loop/recovery_boundary.rs:207-213` returns before checking `resume_from_checkpoint`, and `runner.runners.durable_tasks_enabled` defaults to `true`.
   This puts `D1`, `D2`, `K6`, `K7`, `K9`, and the task half of `S4` on live production paths.

2. **`S7` (with `T10`) blocks Heap-Only Tuple (HOT) updates on renewals, and `settled_at IS NULL` misses lapsed runs.**
   Both `idx_runs_runner_id_status_run_expires_at` and `idx_runs_run_expires_at_unbilled` index `run_expires_at` (`20261108123200_thread_runs.sql:53-61`).
   PostgreSQL skips HOT updates when any index key changes, and `assign_turn_head.sql:101` expires runs without stamping `settled_at`.

3. **`S15` (`secret_id` Foreign Key (FK) on `model.tenant_models`) breaks single-workspace deletion as written.**
   Deleting a workspace sets `tenant_models.workspace_id` to `NULL` (`20261108121500_model_tenant_models.sql:16-19`) and cascades `vault.secrets`.
   A single-column `secret_id` FK with `NO ACTION` then raises `23503` and stops workspace deletion.

4. **The schema declares 76 FKs, not 82, and `SIGNOFF.md` §3 missed an unindexed cascade on `memory.entries`.**
   `SIGNOFF.md:34,134` double-counted six cross-area FKs, while `SIGNOFF.md:610` prints `49 of 76`.
   `memory.entries.workspace_id` cascades deletes with only a partial index (`20261108124700_memory_entries.sql:7,26-27`).

5. **The daemon ignores `thread.compactions.covered_through` when reading chat history.**
   `afd_fleet/src/run/history.rs:239-281` reads turns up to 32 MiB, then the runner drops compacted turns (`afr_agent/src/loop/context/saved.rs:103,116-118`).
   Loading `thread.compactions` before `history::read` shrinks history reads and drops the 2 Round Trip (RT) `ContextLoad` verb.

```text
PLAIN CHAT MESSAGE (6e02193fb, P=1 page, N_chat=30 chat turns, K=4 model calls, 1+ tool calls)

TODAY (6e02193fb)                                 AFTER SIGNED + COMPACTION FILTER
  HTTP auth + workspace:  1-2 RT (omitted in §6)    HTTP auth + workspace:  1-2 RT
  Intake (admit+facts):   2 RT                      Intake (admit+facts):   2 RT
  Assign + gates + issue: 11 RT                     Assign + gates + issue: 11 RT
  Turn resume probe:      12 RT (OFF flag, LIVE!)   Turn resume probe:      0 RT (T1+K1)
  Finished calls:         1 RT                      Finished calls:         0 RT (T6)
  Compaction load:        (later, 2 RT on runner)   Compaction load:        1 RT (before history)
  History + calls_of:     1 + N_chat (31 RT)        History + calls_of:     2P_unc (2 RT, sequence > watermark)
  Memory window:          4 RT                      Memory window:          1 RT (F7)
  Runner context verb:    2 RT                      Runner context verb:    0 RT (in RunPayload)
  Fold asks:              K (4 RT)                  Fold asks:              1 RT (T4)
  Tool records:           5 RT (0 if 0 calls)       Tool records:           1 RT (T3)
  Report commit:          3 RT                      Report commit:          1 RT (T5)
  ─────────────────────────────────────────────     ─────────────────────────────────────────────
  Core total:             75 RT (70 if 0 tools)     Core total:             20 RT (19 without runner context)
  With HTTP + judged:     +1..2 auth, +3 judged     With HTTP + judged:     +1..2 auth, +3 judged
```

## 1. Item-by-item review of `SIGNOFF.md` and new findings

Verdicts follow three labels: `agree`, `disagree`, or `new`.
Every row cites exact source lines on `6e02193fb`.

### Security, structural refactors (`S1` to `S17`), and build order

| ID | Verdict | Evidence (file:line) | Proposed fix |
|---|---|---|---|
| `SECURITY (R9)` | agree | `afd_tenant/src/workspace/sql/authorize_workspace.sql:6`; `afd_tenant/src/workspace/access.rs:61-63`; `afd_tenant/src/workspace/mod.rs:177` | Close arm C first (inner join `identity.users`, drop `$3` and `claimed_account`) at 0 RT, then remove arm B in `S14`. |
| `S1` | agree | `afd_db/schema/20261108123150_thread_threads.sql:10-15`; `afd_fleet/src/run/sql/standing.rs:29-51`; `M265_001` Dim 4.1 | Withdraw `TS1`, `TS3`, `T11` key half, and `FS5` threads half. Compose one shared thread-holder SQL proof inside M265_001 §4. |
| `S2` | agree | `afd_fleet/src/run/sql/commit_report.sql:212`; `afd_fleet/src/run/sql/run/assign_turn_head.sql:110`; `afd_fleet/src/run/installed.rs:21` | Delete `thread.threads.resume_context`, `Installed.context_json`, and `ReportCheckpoint.last_response` during §4's protocol v10 bump. |
| `S3` | agree | `afd_db/schema/20261108123400_thread_turns.sql:58`; `afd_fleet/src/run/sql/run/select_ledger_candidates.sql:43,56` | Use form A (drop `idx_turns_id_recovering` and `BATCH = 100` cap) when turn resume turns on. Reject `TS2` and `KS1`'s task split. |
| `S4` | disagree | `afr_agent/src/loop/recovery_boundary.rs:207-213`; `afd_fleet/src/durable_task/checkpoint/guard.rs`; `afd_fleet/src/run/turn_checkpoint/guard.rs:53-107` | Agree on the one-statement guard (`KS3`). Disagree on calling the task half unverified or off: task checkpoints run live today, so build the task half right after §4. |
| `S5` | agree | `afd_fleet/src/run/turn_checkpoint/` (21 files); `afd_fleet/src/durable_task/checkpoint/` (21 files); `afd_fleet/src/durable_task/checkpoint/pins.rs` | Build the cheaper form now: shared SQL functions for parent chain and answer walk, plus pin fence check and database clock deadlines. Hold full `KS2`. |
| `S6` | disagree | `afd_fleet/src/durable_task/checkpoint/sql/plan_insert.sql:21-22`; `afr_agent/src/loop/recovery_boundary.rs:207-213` | Agree on keeping `SQL-RETRYKEY` and fixing `D1`. Disagree on low urgency: `D1` leaks on live durable task runs today, so fix it in wave 0. |
| `S7` | disagree | `afd_db/schema/20261108123200_thread_runs.sql:53-61`; `afd_fleet/src/run/sql/renew_batch.sql:122-125`; `afd_fleet/src/run/sql/run/assign_turn_head.sql:101`; `afd_runner/src/sql/runner_admin/delete_runner_if_in_state.sql:6-8` | Agree on removing run rows from `runner.history`. Disagree on the HOT claim and single `settled_at` column: drop `run_expires_at` from both partial and active run indexes to get real HOT renewals, and stamp `billed_at` after expiry metering as well as on report. |
| `S8` | agree | `M265_001` §6; `afd_turns/src/view/history/statement/select_detail.sql:9` | Decline on You Ain't Gonna Need It (YAGNI). Re-evaluate only after M265_001 §6 deletes `plan` and `plan_digest` and measures activity write rates. |
| `S9` | agree | `afd_db/schema/20261108125000_fleet_durable_tasks.sql:55-58`; `afd_db/schema/20261108125100_fleet_durable_task_items.sql`; `afd_db/schema/20261108125200_fleet_durable_task_inputs.sql` | Take part (a) one-statement steer after §6, plus `F15` and `NOT NULL` on `durable_task_items.durable_task_id`. Reject (b) and (c). |
| `S10` | disagree | `afd_db/schema/20261108124610_billing_usage_daily.sql:51`; `afd_db/schema/20261108124620_billing_runs_daily.sql`; `afd_fleet/src/run/sql/commit_report.sql:117` | Agree on `run_id` key, single `SECURITY DEFINER` trigger, and dropping `runs_daily`. Add fix: change `fleet_name = EXCLUDED.fleet_name` (`:51`) to `COALESCE(EXCLUDED.fleet_name, d.fleet_name)` so NULL lines cannot erase a fleet name. |
| `S11` | agree | `afd_db/schema/20261108122600_fleet_approval_gates.sql:15,33-34`; `afd_approval/src/sql/resolve_gate.sql:32-33,71-72`; `afd_approval/src/sql/request_grant.sql:41-47,69-70` | Add permanent `grant_id UUID REFERENCES fleet.integration_grants(id) ON DELETE CASCADE` with `UNIQUE (grant_id) WHERE resolved_at IS NULL`, `AND g.resolved_at IS NULL` in `cleared_consent`, `stop_turn.sql:62`, and `EXPLAIN` check. |
| `S12` | agree | `afd_db/schema/20261108122300_fleet_triggers.sql:6-7`; `afd_http/src/services/schedule/plane.rs:33,45,72,116` | Build the statement half at all 8 sites and add composite FK `(fleet_id, workspace_id)` to `fleet.triggers`. Also see `NEW-1` for `memory.entries`. |
| `S13` | agree | `afd_db/schema/20261108121150_model_decision_revisions.sql:23-57` | Replace the `SECURITY DEFINER` trigger with deferred composite FK `(decision_revision_id, id) REFERENCES model.decision_revisions(id, platform_model_id)`. |
| `S14` | agree | `afd_db/schema/20261108120400_identity_users.sql`; `afd_db/schema/20261108120500_identity_memberships.sql`; `afd_tenant/src/workspace/sql/authorize_workspace.sql:6` | Sequence: close arm C, then lighter `I11` (`home_tenant_id UNIQUE`, membership is the only grant), then `I12` (`Owned.user` optional). No orphan-key arm. |
| `S15` | disagree | `afd_db/schema/20261108121500_model_tenant_models.sql:16-19`; `afd_db/schema/20261108121000_vault_secrets.sql:6`; `afd_credential/src/provider/entries/write.rs:67-93,163-178` | Single-column `secret_id UUID REFERENCES vault.secrets(id)` breaks workspace delete (`23503`) because `vault.secrets` cascades while `tenant_models` sets `workspace_id` NULL. Fix by setting `ON DELETE SET NULL (workspace_id, secret_id)` on `fk_tenant_models_workspace` (or composite FK `(secret_id, workspace_id)`). Entry writes lock vault rows only for existence and lock order, settling §13 item 3. |
| `S16` | agree | `afd_db/schema/20261108122000_fleet_fleets.sql:12`; `afd_fleet/src/creation/sql/default_model.sql:5`; `afd_credential/src/catalogue/sql/page.sql:2` | Ship `F11` (deferred FK, refuse on delete), `F12`, `KS5`, and `U1` slot comment together. Keep catalogue cursor cast unless Indy wants a cursor codec change. |
| `S17` | disagree | `afd_db/schema/20261108121100_model_platform_models.sql:20`; `afd_db/schema/20261108122600_fleet_approval_gates.sql:24`; `afd_db/schema/20261108123100_runner_runners.sql:47`; `afd_db/schema/20261108120100_roles_and_privileges.sql` | Agree with `TS6.1`..`TS6.5`, `I14(a,b,d,e,f)`, and `KS6`. Add the two missed boolean `DEFAULT`s (`model.platform_models.decision_enabled` and `fleet.approval_gates.connection_consent`) to the `KS6` default cleanup. |
| `§12 Build order` | disagree | `afr_agent/src/loop/recovery_boundary.rs:207-213`; `SIGNOFF.md:813-824` | Move `D1`, `D2`, and task-side `K9` purge sweep into wave 0 (live on durable tasks today). Move task-side `K6`, `K7`, and `S4` to wave 1 (live today), keeping only `S3`, `K2`, `K3`, and `K5` turn paths behind resume turn-on. |

### Universally Unique Identifier version 7 (UUIDv7) items (`U1` to `U9`) and FK audit (`§3`)

| ID | Verdict | Evidence (file:line) | Proposed fix |
|---|---|---|---|
| `U1` | agree | `afd_turns/src/view/sql/insert_turn.sql:6`; `afd_turns/src/view/sql/insert_access_activity.sql:9` | Keep Nov 08 owner ruling (Postgres `uuidv7()`). Add one comment line in `20261108123400_thread_turns.sql` stating the exception. |
| `U2` | agree | `afd_fleet/src/run/sql/history/select_access_asking_turn.sql:8` | Confirmed the only `->uuid` cast in product SQL. Replace with typed `call_run_id UUID` and `call_number BIGINT` (`F12`). |
| `U3` | agree | `afd_db/schema/20261108122000_fleet_fleets.sql:12`; `afd_fleet/src/creation/sql/default_model.sql:5` | Replace `model_ref TEXT` with `tenant_model_id UUID` + deferred FK (`F11`). |
| `U4` | agree | `afd_credential/src/catalogue/sql/page.sql:2` | Confirmed cursor `e.id::text AS reference` unioned with platform sentinel. Leave unless Indy approves a cursor codec change. |
| `U5` | agree | `afd_db/schema/20261122090200_runner_checkpoints.sql:10`; `afd_db/schema/20261122090300_runner_checkpoint_objects.sql:6` | Split prefixed `"turn:<uuid>"` / `"api:<uuid>"` into `scope_id UUID` + external `repository TEXT` (`KS5`). |
| `U6` | agree | `afd_db/schema/20261108125500_runner_decision_calls.sql:13`; `af_wire/src/durable_task/assessment.rs:17-21` | Store `action_group_id UUID` and bind `Uuid7` on the wire; replace `LIKE` with equality (`KS5`). |
| `U7` | agree | `afd_db/schema/20261108123150_thread_threads.sql:14` | Delete `thread.threads.resume_context` (`S2`). |
| `U8` | agree | `afd_db/schema/20261108123500_runner_history.sql:7` | Stop writing per-run rows to `runner.history` (`S7` with corrected indexes). |
| `U9` | agree | `afd_db/schema/20261108124600_billing_usage_lines.sql:11`; `afd_fleet/src/run/sql/commit_report.sql:117`; `afd_fleet/src/run/sql/renew_batch.sql:141` | Make `run_id UUID` the key and drop `work_type` / `work_id` (`S10`). |
| `FK-TOTAL` | disagree | All 55 files under `afd_db/schema/*.sql`; `SIGNOFF.md:34,128-134,610` | Correct total from 82 to **76 declared FKs** (27 named, 49 inline unnamed). Six cross-area FKs were double-counted across areas. |
| `FK-MISSING` | disagree | `afd_db/schema/20261108124700_memory_entries.sql:6-7,26-27`; `afd_db/schema/20261122090100_runner_checkpoint_bases.sql` | Agree with all 10 rows in `SIGNOFF.md` §3 (fixing `S15` as above). Add `memory.entries.workspace_id`: partial index `WHERE workspace_visible` cannot back its `ON DELETE CASCADE`, causing a sequential scan on workspace delete (also unproved against `fleet_id`). |

### Per-message recount (`§6`), statement trims (`§7`), defects (`§8`), limits (`§9`), and open checks (`§13`)

| ID | Verdict | Evidence (file:line) | Proposed fix |
|---|---|---|---|
| `§6 Recount` | disagree | `afd_fleet/src/run/history.rs:262-268`; `afd_tenant/src/workspace/mod.rs:107`; `afr_supervisor/src/run_loop/settle.rs:28`; `afr_agent/src/loop/conversation.rs:19` | Core count is `40 + P + N_chat + K` for >=1-tool runs and `35 + P + N_chat + K` for 0-tool replies. After M265_001 §1, `N` is chat turns only (`N_chat`), because task turns skip `calls_of`. HTTP auth adds 1 to 2 RT, judged hosts add 3 RT, and `T4` saves 0 RT on 1-call replies. |
| `T1+K1` | agree | `afd_fleet/src/run/deliver/issue.rs:94-103`; `afd_fleet/src/run/turn_checkpoint/head.rs:26-33`; `afd_fleet/src/run/turn_checkpoint/guard.rs:53-174` | Verified 12 RT exact (`BEGIN`, 10 statements, `COMMIT`) running with `resume_from_checkpoint = false`. Gate on `checkpoint_resume_enabled()` and `producer` skip check in wave 0. |
| `T2` | agree | `afd_fleet/src/run/history.rs:195,216,250-268` | Batch `calls_of` per page (1 query per page, 1 checkout). Combine with `NEW-2` (compaction watermark filter) to cut pages too. |
| `T3` | agree | `afd_fleet/src/run/tool_detail/store.rs:37-53`; `afr_supervisor/src/run_loop/settle.rs:28` | Fold lock, fence check, served turns, and upsert into 1 statement (5 to 1 RT) after §4. Keep locking read on served turns. |
| `T4` | agree | `afr_agent/src/loop/construction.rs:67`; `afr_agent/src/loop/conversation.rs:19`; `afd_fleet/src/run/sql/fold/assign_inputs.sql` | Push an "input waits" frame on all fold-admissible admits during §4's protocol v10 bump. Keep post-answer backstop; saves `K - 1` RT (`0` when `K = 1`). |
| `T5` | agree | `afd_fleet/src/run/commit/mod.rs:122-125,307`; `afd_fleet/src/run/deliver/issue.rs:214-227` | Single-statement autocommit for plain chat reports (3 to 1 RT), keeping durable-task reports transactional. |
| `T6` | agree | `afd_fleet/src/run/deliver/issue.rs:104-111`; `afd_fleet/src/run/envelope.rs:73` | Skip `finished_calls` when `acquired.earlier_runs == 0` (1 to 0 RT on every first run). |
| `T7` | agree | `afd_turns/src/view/steer/mod.rs:202,236`; `afd_turns/src/sql/run_facts.sql:17-57` | Keep declined: folding best-effort `run_facts` into `admit_one` serializes senders and fails sends on read errors. |
| `T8` | disagree | `afd_fleet/src/run/context.rs:74,98`; `afr_agent/src/loop/context/saved.rs:81,103,116-118`; `afr_agent/src/loop/context/summary.rs:28-32` | M265_001 §1 already made task runs skip `ContextLoad` (`summary.rs:28-32`). Better than `T8` (2 to 1 RT): load `thread.compactions` once during daemon assignment before `history::read`, embed it in `RunPayload`, and drop the runner `ContextLoad` verb completely (2 to 0 RT on runner, +1 RT on daemon, plus cuts `history::read` to uncompacted turns). |
| `T9` | agree | `afd_fleet/src/run/web/` | Trim web search/extract (17 to 8 RT) after §4. |
| `T15` | agree | `afd_runner/src/history/`; `afd_runner/src/list/` | Trim runner history page (6 to 1 RT) and `list_runners` twin (5 to 1 RT). |
| `K10` | agree | `afd_runner/src/capacity/sql/share_host.sql` | Lower host lock strength to cut lock waits (0 RT). |
| `K11` | agree | `afd_runner/src/heartbeat/` | Trim heartbeat on hosts with no park (3 to 2 RT); keep parked index. |
| `K2`..`K5` | agree | `deploy/fly/agentsfleetd-{dev,prod}/agentsfleetd.toml:85`; `afr_supervisor/src/recovery/turn/capture.rs:153-201` | Turn-side checkpoint trims stay off until `resume_from_checkpoint` turns on. Wait for Indy on `K4`'s new column. |
| `K6`, `K7`, `K9` | disagree | `afr_agent/src/loop/recovery_boundary.rs:207-213`; `afd_db/schema/20261108123100_runner_runners.sql:47`; `afr_supervisor/src/recovery/capture.rs:178-299` | Misclassified as off in `SIGNOFF.md` §7. Durable tasks run checkpoints live today, so `K6`, `K7` (89 to 76 or 53 RT), and `K9` purge sweeps pay back immediately on live task traffic. |
| `F1`..`F10`, `F13`, `F15`, `F16` | agree | `afd_fleet/src/durable_task/`; `afd_memory/src/postgres/mod.rs:79-100`; `afd_cron/src/model.rs:28,36`; `afd_fleet/src/run/usage/slice.rs:83` | Agree with all adversary-corrected verdicts. Note `usage_owner.sql` (`F_verdicts.md:251`) runs on plain single-run renew (`renew/extend.rs:147`) and original usage (`usage/original.rs:63`), not batch renew or report. |
| `I2`..`I10` | agree | `afd_tenant/`; `afd_identity/`; `afd_vault/src/delete.rs:97-129`; `afd_connector/src/slack/mod.rs:31` | Agree with all adversary-corrected verdicts (`I3` cache declined, `I4(b)` rejected, `I5` without lock, `I8` superseded if corrected `S15` is signed). |
| `D1`..`D6` | disagree | `dc/sql/plan_insert.sql:21-22`; `dc/sql/purge_complete.sql`; `tc/sql/reader_capacity.sql`; `deliver/issue.rs:94`; `durable_task/report/row.sql:5`; `M265_001:203` | Agree all six must be fixed. Upgrade `D1` and `D2` from "off" to **live leaks** because durable task checkpoints run in production today. |
| `§9 Limits` | disagree | `SIGNOFF.md:752-762`; `afr_agent/src/loop/durable_task.rs:164,286` | Agree with all 6 listed limits. Add 7th invented limit: `for page in 0..64` with `limit: 4` (`durable_task.rs:164,286`), silently capping task input catch-up at 256 items. |
| `§13 Open` | disagree | `afr_agent/src/loop/recovery_boundary.rs:207-213`; `afd_credential/src/provider/entries/write.rs:67-93,163-178` | Two of four open items are now settled from source: task checkpoints run live today, and entry writes lock vault rows only for existence and lock order. `EXPLAIN` plans and `T12` commit order still need database runs. |

### M265_001 §1 to §3 code review (`e38dbae3a`, `e0e3a5707`, `82b5110fe`)

| ID | Verdict | Evidence (file:line) | Proposed fix |
|---|---|---|---|
| `M265-D1` | new | `afd_fleet/src/run/context.rs:89-94,112-141`; `afd_fleet/src/run/sql/context/select_run_thread.sql:6`; `afd_turns/src/context/fenced_insert.sql:20-21` | **Fixed in this PR.** `load_context` refuses chat summary reads for task runs, but `save_context` ignored `held.durable_task`, allowing a task run to overwrite `thread.compactions`. Reject `held.durable_task` in `save_context` with `stale_fence()`. |
| `M265-D2` | new | `afd_fleet/src/run/history_assignment.rs:53-78,182`; `afd_fleet/src/run/deliver/issue.rs:94,112-116` | **Fixed in this PR.** Every durable task continuation (`TurnKind::Continuation`, `turn_resume = None`) fell into `access_asking_turn` and acquired a Postgres pool connection in parallel with `window_for`, only to fail parsing `QuestionAnswer`. Short-circuit `HeadKind::DurableTask` and parse `QuestionAnswer` before `pool.acquire()`. |
| `M265-D3` | new | `afd_fleet/src/durable_task/report/mod.rs:109-120`; `afd_fleet/src/durable_task/report/settle.rs:79-88,109-118`; `afd_fleet/src/durable_task/sql/read.sql:10-13` | **Fixed in this PR.** If `settle` rejects a published task's `Blocked` report (e.g. `goal_evidence_changed` or watermark mismatch) into an unarmed `Blocked` state, `announce()` still called `recheck()` and hit GitHub. Gate `recheck()` on `snapshot.dependency.as_ref().is_some_and(\|wait\| wait.active)`. |
| `M265-FLL` | new | `afd_fleet/src/run/history.rs:1-388` | **Fixed in this PR.** File reached 388 lines (over the 350-line File Length Limit (FLL)). Split frame fitting into `afd_fleet/src/run/history_frame.rs` within `afd_fleet`. |
| `M265-NLR` | agree | `afd_fleet/src/durable_task/sql/pending_inputs.sql:12,19`; `afd_fleet/src/durable_task/inputs/mod.rs:225` | Dead `$12` boolean bind (`true`) left after §2 removed the `assigned` Common Table Expression (CTE). Remove in §6 when input reading is rewritten (or alongside `NEW-3`). |

### New architectural, SQL, and Rust code findings (`NEW-1` to `NEW-10`)

| ID | Verdict | Evidence (file:line) | Proposed fix |
|---|---|---|---|
| `NEW-1` | new | `afd_db/schema/20261108124700_memory_entries.sql:6-7,26-27` | `memory.entries.workspace_id` cascades workspace delete without a full index (`idx_entries_workspace_id_shared_updated_at` is partial `WHERE workspace_visible`) and does not prove `workspace_id` matches `fleet_id`. Add composite FK `(fleet_id, workspace_id) REFERENCES fleet.fleets(id, workspace_id)` (with `S12`) and drop the standalone unindexed workspace cascade, or add a full `workspace_id` index. |
| `NEW-2` | new | `afd_fleet/src/run/history.rs:239-281`; `afd_fleet/src/run/sql/history/select_finished_before.sql:9-18`; `afr_agent/src/loop/context/saved.rs:103,116-118` | History reads ignore `thread.compactions.covered_through`, shipping up to 32 MiB of already-compacted turns that the runner discards. Load `thread.compactions` on the daemon before `history::read`, embed it in `RunPayload`, filter `a.sequence > $covered_through` when scope/model/pinned match, and drop the runner `ContextLoad` verb (-2 RT on runner, +1 RT on daemon, `O(uncompacted)` history). |
| `NEW-3` | new | `afr_agent/src/loop/durable_task.rs:62,101`; `afd_fleet/src/durable_task/inputs/mod.rs:51-98` | Every durable task run calls `durable_task_inputs` (13+ RT inside one transaction: guard, context, `current_message`, `accepted`, `pending_humans` with `slack_person_allowed`, `recover::read`, `candidates`, `deadline`) before EVERY model call and after EVERY action group, even though §1 removed task tools from task runs and §2 stopped task runs from claiming unbound human messages. Strip human/candidate/recovery queries for task runs and only fetch `accepted_inputs` when `input_sequence` moved (via push frame or renewal piggyback). |
| `NEW-4` | new | `afd_fleet/src/run/deliver/issue.rs:112-116`; `afd_fleet/src/run/history.rs:195,216` | Two connection-pool issues: `future::join(assignment_history, window_for)` holds two pool connections at once on one request, and `Conversations::read` checks out a fresh pool connection per `calls_of` (`N_chat + 1` checkouts). Acquire one connection per history read (with `T2` batching) and sequence behind `window_for`. |
| `NEW-5` | new | `af_core/src/id.rs:68,109-113,315-332` | `Uuid7(Box<str>)` heap-allocates 36 bytes on every parse/clone, reparses text with `uuid::Uuid::parse_str` on every `sqlx::Encode`, and allocates twice on `sqlx::Decode` (`String` then `Box<str>`). Store `Uuid7([u8; 16])` (or a `Copy` 16-byte wrapper with stack formatting via `uuid::fmt::Hyphenated`) to make IDs `Copy` and remove thousands of heap allocations per request. |
| `NEW-6` | new | `afd_fleet/src/run/tool_detail/store.rs:78-94,153,158-170` | `changes_text` builds `serde_json::Map` with three `to_owned()` keys per `FileChange` (which already derives `Serialize`); `sources` allocates an intermediate `serde_json::Value`; `served_turns` clones `Vec<Uuid7>` into `BTreeSet<String>`. Serialize slices directly with `serde_json::to_string` and match `BTreeSet<Uuid7>` by borrowing. |
| `NEW-7` | new | `afd_fleet/src/run/sql/run/select_ledger_candidates.sql:13,34-38` | `select_ledger_candidates` already joins `runner.runners host ON host.id = $2` (`:13`), yet lines 34 to 38 run a nested subquery on `runner.runners WHERE id = $2` unpacking JSON Binary (JSONB) `labels` into `text[]`. Compare `to_jsonb(z.required_tags) <@ host.labels` directly (or change `runner.runners.labels` to `TEXT[]`). |
| `NEW-8` | new | `afd_db/schema/20261108124610_billing_usage_daily.sql:51` | `fleet_name = EXCLUDED.fleet_name` overwrites a known fleet name with `NULL` if a later metering batch carries only NULL `fleet_name` lines. Change to `COALESCE(EXCLUDED.fleet_name, d.fleet_name)` inside `S10`. |
| `NEW-9` | new | `afd_db/schema/20261108123200_thread_runs.sql:53-61`; `afd_fleet/src/run/sql/renew_batch.sql:122-125`; `afd_fleet/src/run/sql/run/assign_turn_head.sql:101` | Concrete index design for real HOT renewals in `S7`: replace `idx_runs_runner_id_status_run_expires_at` and `idx_runs_run_expires_at_unbilled` with partial indexes that omit `run_expires_at` and `last_metered_at` (for example `(runner_id) WHERE status = 'active'` and `(runner_id) WHERE billed_at IS NULL`), and stamp `billed_at` on both report settlement and expiry metering. |
| `NEW-10` | new | `afd_fleet/src/durable_task/row.rs:128-146`; `afd_fleet/src/durable_task/sql/read.sql:10-25` | `read.sql` builds JSONB objects with `jsonb_build_object` only to cast them to `::text`, then `row.rs` parses `target` into `serde_json::Value` and re-deserializes into `BoundPr` (double parse) and hashes `dependency` / `publication` strings on every read. Use a tagged enum `#[serde(tag = "kind")]` for single-pass target decoding and avoid unnecessary `::text` round trips. |

## 2. Re-count of `SIGNOFF.md` §6 on `6e02193fb`

I re-traced one plain chat message from HTTP intake to report commit on commit `6e02193fb`.
`P` is history pages read, `N_chat` is earlier finished non-task turns, and `K` is model calls.

```text
Step                                 Source on 6e02193fb                                   RT (6e02193fb)
--- HTTP boundary (omitted in SIGNOFF.md §6)
0a  API credential lookup            JWT = 0 RT; afc_/agt_t stored key = 1 RT              0..1
0b  Workspace ownership              afd_tenant/src/workspace/mod.rs:107                   1
--- Intake: POST /messages
1   Admit turn                       afd_turns/src/view/steer/mod.rs:202                   1
2   Steer disposition facts          afd_turns/src/view/steer/mod.rs:236                   1
--- Assignment: runner pull
3   Ledger candidates                afd_fleet/src/run/assign/ledger.rs:114                1
4   Win turn head                    assign/ledger.rs:160-186 (BEGIN + stmt + COMMIT)      3
5   Wallet balance floor             afd_fleet/src/run/start_check/gates.rs:51             1
6   Approved grants                  afd_fleet/src/run/deliver/mod.rs:49                   1
7   Issue run                        issue/mod.rs:97-145 (BEGIN + 3 stmts + COMMIT)        5
8   Turn checkpoint resume probe     deliver/issue.rs:94 -> tc/{head,guard,allocation}     12  (LIVE with flag OFF!)
9   Finished calls (prior attempts)  deliver/issue.rs:104                                  1
10  History pages                    run/history.rs:250                                    P
11  Tool calls per non-task turn     run/history.rs:262-268 (task turns skipped in §1!)    N_chat
12  Memory window                    afd_memory/src/postgres/mod.rs:79-100                 4   (5-6 if shared)
--- Runner verbs
13  ContextLoad                      run/context.rs:74,98 (task runs skip in §1)           2
14  Fold asks                        afr_agent/src/loop/conversation.rs:19                 K   (K+1 if inputs_waiting)
15  Tool records                     afr_supervisor/src/run_loop/settle.rs:28              5   (0 if 0 tool calls)
--- Report
16  Commit report                    afd_fleet/src/run/commit/mod.rs:122-125,307           3
──────────────────────────────────────────────────────────────────────────────────────────────────────
Core sum (>=1 tool call, non-judged) = 40 + P + N_chat + K   (41 + N_chat + K at P = 1)
Core sum (0 tool calls, non-judged)  = 35 + P + N_chat + K   (36 + N_chat + K at P = 1)
Judged host extras (deliver/issue.rs:93,117; issue/mod.rs:112): +3 RT
Active run renewals (every 10 s):    +1 batch RT (shared across runs on the runner)
```

M265_001 §1 (`e38dbae3a`) changed two counts relative to `3878295b4`.
First, `history.rs:262-268` skips `calls_of` when `row.durable_task_id.is_some()`, so `N` shrinks to `N_chat`.
Second, `afr_agent/src/loop/context/summary.rs:28-32` stops durable task runs from sending `ContextLoad`, saving 2 RT on every task run.

Two nuances in `SIGNOFF.md` §6 also stand out on re-count.
`afr_supervisor/src/run_loop/settle.rs:28` posts tool records only when calls exist, so 0-tool replies pay 0 RT instead of 5 RT.
`T4` saves `K - 1` RT, or 0 RT on a 1-call reply, because `inputs_waiting = false` skips ask one and the backstop stays.

## 3. UUIDv7 adherence and why deviations exist

I parsed all 55 files in `rustd/crates/daemon/afd_db/schema/*.sql` (53 tables) and grepped all `.sql` and `.rs` files on `6e02193fb`.
No production file uses `gen_random_uuid`, `uuid_generate`, or `Uuid::new_v4` (`afd_db/tests/integration_uuid_text.rs:39` is the sole test match).
Every minted entity ID column has type `UUID` and is validated at the boundary by `Uuid7::parse` (`af_core/src/id.rs:78-83,274-276`).

Of the 53 tables, 41 use `id UUID PRIMARY KEY` minted by `Entropy::uuid7`.
The 12 tables without `id UUID PRIMARY KEY` all have deliberate, valid structural reasons:

| Table (schema file:line) | Primary key or unique key | Why it deviates from `id UUID PRIMARY KEY` |
|---|---|---|
| `model.revision` (`20261108121300`:3) | `id SMALLINT` (`CHECK (id = 1)`) | Singleton monotonic counter row; a UUID adds nothing. |
| `model.platform_defaults` (`20261108121400`:3) | `provider TEXT` | One config row per provider name; natural upsert key. |
| `fleet.activity_counters` (`20261108123000`:4) | `fleet_id UUID` (FK to `fleet.fleets`) | Strict 1:1 counter extension of a fleet; avoids a second index and surrogate ID. |
| `billing.wallets` (`20261108124400`:4) | `tenant_id UUID` (FK to `identity.tenants`) | Strict 1:1 wallet per tenant; natural lock and debit key. |
| `billing.usage_daily` (`20261108124610`:4,19-20) | `UNIQUE NULLS NOT DISTINCT (tenant_id, day, work_type, fleet_id, model)` | Rebuildable upsert rollup keyed by billing dimensions; `fleet_id` is nullable. |
| `billing.runs_daily` (`20261108124620`:4,13-14) | `UNIQUE NULLS NOT DISTINCT (tenant_id, day, work_type, fleet_id, model)` | Same rollup pattern; `S10` deletes this table completely. |
| `runner.decision_payloads` (`20261108125600`:3) | `decision_call_id UUID` (FK to `runner.decision_calls`) | Strict 1:1 cold payload split off `decision_calls`. |
| `connector.person_links` (`20261108131900`:3,14) | `(workspace_id, team_id, external_user_id)` | Natural external Slack identity map; upserted by external triple. |
| `runner.checkpoint_purges` (`20261122090400`:4) | `checkpoint_object_id UUID` | Strict 1:1 purge custody record per deleted checkpoint object. |
| `runner.checkpoint_object_refs` (`20261122090600`:4,8) | `UNIQUE (checkpoint_id, object_id)` | Pure many-to-many join table between checkpoints and objects. |
| `thread.replay_receipts` (`20261122090800`:9) | `(scope, operation_id)` | Idempotency ledger matching `SQL-RETRYKEY`. |
| `thread.run_web_calls` (`20261127164600`:13) | `(run_id, call_number, vendor, operation)` | Per-call idempotency key for web tool calls. |

Every remaining UUIDv7 break (`U1` to `U9` in `SIGNOFF.md` §2) holds on `6e02193fb`.
Only one product statement casts text to UUID (`select_access_asking_turn.sql:8`), and only two cast UUID to text (`catalogue/sql/page.sql:2`, `creation/sql/default_model.sql:5`).
Only two statements call Postgres `uuidv7()` (`insert_turn.sql:6`, `insert_access_activity.sql:9`, approved by Indy on Nov 08, 2026).

## 4. Foreign key audit: 76 actual, not 82

Parsing every `REFERENCES` clause in `rustd/crates/daemon/afd_db/schema/*.sql` on `6e02193fb` yields **76 declared FKs** (27 named, 49 inline unnamed).
`SIGNOFF.md:34,134` reported 82 because the four area reviews summed `15 + 23 + 14 + 30`, double-counting six cross-area FKs.
`SIGNOFF.md:610` itself prints the true denominator (`49 of 76`).

| Owning schema | Declared FKs | Notes |
|---|---:|---|
| `billing` | 1 | `wallets.tenant_id`; `usage_lines`, `usage_daily`, `runs_daily`, `ledger_entries` intentionally carry 0 FKs so money outlives tenant/fleet deletion. |
| `connector` | 6 | All valid. |
| `fleet` | 14 | Missing FKs: `fleets.model_ref -> model.tenant_models` (`F11`), `triggers (fleet_id, workspace_id) -> fleets` (`S12`), `approval_gates.grant_id -> integration_grants` (`S11`), `approval_gates.turn_id -> thread.turns`. |
| `identity` | 10 | All inline unnamed; `cli_credentials.tenant_id` is redundant (`I9`). |
| `memory` | 2 | `entries.workspace_id` cascades deletes with only a partial index (`NEW-1`). |
| `model` | 8 | `tenant_models` lacks a vault secret FK (`S15`, needs `SET NULL (workspace_id, secret_id)`); `platform_models.decision_revision_id` uses a trigger instead of composite FK (`S13`). |
| `runner` | 21 | `checkpoints.fleet_id` is redundant (`KS6.1`); `checkpoint_bases.workspace_id` cascade is unindexed (`KS6.3`). |
| `thread` | 13 | `runs` omits fleet and turn FKs on purpose so settled run history outlives fleet purge (`20261108123200_thread_runs.sql:3-7`). `turns.input_run_id` and `deliveries.turn_id` need comment lines (`TS6.2`). |
| `vault` | 1 | `secrets.workspace_id -> identity.workspaces` (`ON DELETE CASCADE`). |
| **Total** | **76** | **0 invalid; 5 missing (including `memory.entries` scope proof); 3 redundant; 2 unindexed cascades.** |

## 5. End-to-end architectural and Rust code analysis

### Normalization vs denormalization

The schema separates hot lease rows (`thread.threads`), append-heavy logs (`thread.turns`, `thread.items`, `billing.usage_lines`), and pre-aggregated rollups (`billing.usage_daily`, `fleet.activity_counters`).
That overall split is sound, because rollups avoid scanning millions of usage rows on every billing page and fleet budget gate.
However, four concrete places denormalize the wrong data or break update locality:

- **`thread.threads` (`20261108123150_thread_threads.sql`)**: `resume_context` stores a full reply copy on the hottest lease row. `renew_batch.sql` rewrites it every 10 seconds with zero readers (`S2`).
- **`thread.runs` (`20261108123200_thread_runs.sql`)**: Two indexes include `run_expires_at` (`:53-61`), blocking PostgreSQL HOT updates on every renewal. Fixing both indexes (`NEW-9`) makes renewals heap-only updates.
- **`thread.turns` (`20261108123400_thread_turns.sql`)**: The table holds 36 columns and 12 indexes across intake, steering, delivery, checkpoints, and task activity. `idx_turns_id_recovering` forces 12 index rewrites per checkpoint head update (`S3` form A drops it when turn resume turns on).
- **`memory.entries` (`20261108124700_memory_entries.sql`)**: Each row copies `workspace_id` because `memory_runtime` cannot read `fleet.fleets`. No constraint proves `workspace_id` matches `fleet_id`, and its cascade lacks a full index (`NEW-1`).

### Auth, identity, tenant, vault secrets, and workspace

The boundary separates JSON Web Token (JWT) claims, stored `afc_` / `agt_t` keys, workspace ownership, and `api_runtime` vs `memory_runtime` roles.
Three defects weaken this plane today:

- **Three authorization stores (`S14` + `R9`)**: `identity.users.tenant_id`, `identity.memberships`, and the JWT `tenant_id` claim all grant access (`authorize_workspace.sql:6`). Closing arm C removes unaudited claim-only owner access at 0 RT. Lighter `I11` and `I12` make `identity.memberships` the single grant.
- **Manual three-lock secret delete (`S15`)**: `afd_vault/src/delete.rs:97-129` runs 7 RT across two crates because `model.tenant_models.secret_ref` is text. Moving to `secret_id UUID` removes the manual lock protocol. Add `ON DELETE SET NULL (workspace_id, secret_id)` to `fk_tenant_models_workspace` so workspace deletion still works.
- **Role grant drift (`I14(f)`)**: `20261108120100_roles_and_privileges.sql` omits `thread` from three privilege lists.

### Chat, turns, threads, items, runs, runners, and billing

Chat threads (`thread.threads`), turns (`thread.turns`), tool items (`thread.items`), and runs (`thread.runs`) model the fleet lifecycle cleanly.
Three structural leaks hurt runtime cost today:

- **Daemon history ignores compaction (`NEW-2`)**: `thread.compactions.document` already stores `covered_through`. Loading that row before `history::read` lets the daemon filter `a.sequence > $covered_through` and embed it in `RunPayload`. That drops the runner `ContextLoad` verb and stops shipping compacted turns.
- **Task input polling runs 13+ RT per model call (`NEW-3`)**: `afr_agent/src/loop/durable_task.rs:62,101` calls `durable_task_inputs` before every model call and after every action group. After M265_001 §1 and §2, `inputs/mod.rs:51-98` still queries `pending_humans`, `recover::read`, and `candidates` every time.
- **Billing triggers scale per row (`S10` + `NEW-8`)**: `trg_usage_lines_bump_budget` runs `FOR EACH ROW` beside a separate `billing.runs_daily` table. One `FOR EACH STATEMENT` trigger over `usage_lines.run_id` cuts `N + 4` internal statements to 4. Using `COALESCE(EXCLUDED.fleet_name, d.fleet_name)` also prevents NULL clobbers.

### Checkpoints and restore concept and abstraction

Checkpoints exist in two near-identical subsystems: `afd_fleet/src/run/turn_checkpoint/` (`tc/`, 21 files) and `afd_fleet/src/durable_task/checkpoint/` (`dc/`, 21 files).
The runner mirrors this split across `afr_supervisor/src/recovery/{capture,restore}.rs` and `afr_supervisor/src/recovery/turn/capture.rs`.
The cryptographic custody is sound, because restore checks manifest and history roots before trusting saved bytes (`restore.rs:260-285`).

The SQL and ownership layering around checkpoints carries heavy bloat:

- **Task checkpoints run live today**: `recovery_boundary.rs:207-213` enables task saves before checking `resume_from_checkpoint`. Every durable task save pays `dc/`'s 89 RT, leaks retry receipts (`D1`), and leaves purge rows behind (`D2`).
- **Repeated guard transactions (`S4`)**: Both `tc/` and `dc/` open with 7 to 10 statements and repeated `SELECT clock_timestamp()` calls. One locking CTE matches `dt/decision/sql/issue.sql:26-88`.
- **Drift between `tc/` and `dc/` (`S5`)**: Retention counts (2 vs 3), pin lifetimes (2 vs 30 min), and clocks drifted without force. Unifying shared SQL walks avoids forcing `KS1`'s task-table split.

### Rust code structure and performance

The Rust crates use traits (`Thread`, `Biller`, `DurableTaskReportOwner`, `CheckpointStore`), borrowed wire strings (`Cow<'a, str>`), and zero `unwrap` in production.
Five code-level bottlenecks are worth fixing in M265_002:

- **`Uuid7(Box<str>)` allocation churn (`NEW-5`)**: Every `Uuid7` heap-allocates 36 bytes (`af_core/src/id.rs:68`). `sqlx::Encode` reparses text on every bind (`:109-113,315-320`), and `sqlx::Decode` allocates twice (`:322-332`). A `Copy` `[u8; 16]` representation eliminates heap allocations across hot structs.
- **Connection pool discipline (`NEW-4`)**: `deliver/issue.rs:112-116` holds two pool connections at once via `future::join`. `Conversations::read` (`history.rs:195,216`) also checks out a fresh connection for every turn's `calls_of`.
- **Redundant JSON building and clones (`NEW-6`, `NEW-10`)**: `tool_detail/store.rs:91,153,158-170` hand-builds `serde_json::Map` for `FileChange` (which derives `Serialize`) and converts `Vec<Uuid7>` into `BTreeSet<String>`. `durable_task/row.rs:128-146` double-parses `target` JSON on every task read.
- **Redundant SQL subquery (`NEW-7`)**: `select_ledger_candidates.sql:34-38` re-queries `runner.runners` and unpacks JSONB `labels` even though `host` is joined at line 13.
- **File size (`M265-FLL`)**: `afd_fleet/src/run/history.rs` reached 388 lines. This Pull Request (PR) splits frame fitting into `history_frame.rs`.

## 6. M265_001 §1 to §3 review and fixes in this PR

I checked commits `e38dbae3a` (§1), `e0e3a5707` (§2), and `82b5110fe` (§3) against M265_001 Dimensions 1.1 to 3.4 and `.orly/standards/`.
The core Dimension logic holds across all three Sections.
Task runs get no chat history or task tools (§1), claim no unbound messages (§2), and arm waits when published tasks block (§3).

This PR fixes four gaps strictly within the approved scope:

1. **`M265-D1` (`afd_fleet/src/run/context.rs:112-141`)**: `save_context` skipped `held.durable_task`, so a task run could overwrite `thread.compactions`. The fix rejects `held.durable_task` with `stale_fence()`, tested in `task_runs/history.rs`.
2. **`M265-D2` (`afd_fleet/src/run/history_assignment.rs:46-78,178-197`)**: Every task continuation acquired a Postgres pool connection in `access_asking_turn` before parsing `QuestionAnswer`. The fix returns early on `HeadKind::DurableTask` and parses `QuestionAnswer` before `pool.acquire()`, tested in `history_tests.rs`.
3. **`M265-D3` (`afd_fleet/src/durable_task/report/mod.rs:109-120`)**: When `settle` rejected a published `Blocked` report unarmed, `announce()` still ran `recheck()` against GitHub. The fix requires `snapshot.dependency.as_ref().is_some_and(|wait| wait.active)`, tested in `report_wait/blocked.rs`.
4. **`M265-FLL` (`afd_fleet/src/run/history.rs`)**: Frame fitting and its constants move into sibling `afd_fleet/src/run/history_frame.rs`, putting both files well below 350 lines.

This PR leaves every held item untouched: §4 to §8, R9, checkpoint refactors, protocol `VERSION`, and release `VERSION`.
