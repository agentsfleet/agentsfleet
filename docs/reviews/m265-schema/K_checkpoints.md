# K — Checkpoints and runners: schema and statement review

Repository `agentsfleet` at `3878295b4` (main), read-only. Every count below is static: read from
source, not measured. RT means one network round trip to Postgres (`BEGIN` and `COMMIT` are one
each; each `sqlx::query*` is one; the pool adds none per acquire for runtime roles,
`rustd/crates/daemon/afd_db/src/pool/open.rs:63-88`).

Path abbreviations used in every citation:

| short | full path |
|---|---|
| `tc/` | `rustd/crates/daemon/afd_fleet/src/run/turn_checkpoint/` |
| `dc/` | `rustd/crates/daemon/afd_fleet/src/durable_task/checkpoint/` |
| `dt/` | `rustd/crates/daemon/afd_fleet/src/durable_task/` |
| `run/` | `rustd/crates/daemon/afd_fleet/src/run/` |
| `rn/` | `rustd/crates/daemon/afd_runner/src/` |
| `rec/` | `rustd/crates/runner/afr_supervisor/src/recovery/` |
| `schema/` | `rustd/crates/daemon/afd_db/schema/` |
| `wire/` | `rustd/crates/protocol/af_wire/src/` |

## 1. Answer first

1. Structure first (KS1–KS6): two daemon modules of 3,245 and 3,302 lines and 99 statement files (703 lines) drive the same seven tables, once per owner. One owner row for the head, `owner_id` on every checkpoint, one guard statement and receipts on the checkpoint row make it one custody path of about 60 statement files, and saves stop rewriting `thread.turns` and `fleet.durable_tasks`.
2. Per chat message: assignment probes for a checkpoint on a turn that has never saved. 12 RT, 10 statements, 6 row locks, zero rows found (`run/deliver/issue.rs:94-103`). K1 makes it 0.
3. API-only turn save: 49 RT today (Begin 26 + Commit 23), 12 of them a lone `SELECT clock_timestamp()`. 25 with KS3 alone, 9 with K2–K4 on top, 8 with KS4.
4. Turn save with files: 119 RT for one object batch and one page; each further page costs 23 (20 to write, 3 again at Commit). 51 flat for a frame of pages after KS3 and K3–K6, 49 with KS4.
5. Turn restore, API-only: 67 RT (resume 15, Read 20, Adopt 17, PinRelease 15) down to 19 (KS3, K3, K8). Task save, one batch and one page: 89 down to 50 (KS3, K4–K7).
6. Every Commit, both owners, runs a JSON-filtered walk of the fleet's activity turns (`afd_turns/src/view/sql/latest_save_notice.sql`) that reads every one of them when no notice exists. K4 replaces it with a column the guard already holds.
7. UUIDv7: every identifier column in area K is `uuid`, minted by `af_crypto::entropy` as version 7. Four TEXT columns hold minted identifiers inside composed strings (KS4, KS5). No version CHECK exists, which is what SQL-ID asks for.
8. Foreign keys: all 23 are valid. Findings (KS6): one redundant key and index, three ownerless `owner_run_id` columns with no explaining comment, a parent key that proves workspace and not owner, one cascade with no covering index.
9. Two leaks: a task's checkpoint receipts in `thread.replay_receipts` are never deleted (KS4), and completed rows in `runner.checkpoint_purges` are never deleted (KS6).
10. Before and after are counted the same way, from the callers; the "after" numbers are design counts, not measurements.

## 2. UUIDv7 adherence

Greps run over `rustd/crates/**/*.sql`:

- `gen_random_uuid`, `uuid_generate`, `uuidv4`: zero hits.
- `uuidv7()`: two hits, both outside area K: `rustd/crates/daemon/afd_turns/src/view/sql/insert_turn.sql:6` and `insert_access_activity.sql:9` mint in Postgres, not through `af_core::id`. Flagged for the turns area.
- `::uuid` and `::uuid[]` in K statements: every hit annotates a parameter already bound as `Uuid7` (`tc/sql/objects_scope.sql:3,13`, `tc/sql/refs_insert.sql:2`, `tc/sql/adopt_folds.sql:3`, `dc/sql/history.sql:2`, `dc/sql/object_ids.sql:6,19,25`, `rn/capacity/sql/lock_host.sql:5`, `rn/capacity/sql/census.sql:14`). None casts a stored column.
- `::text` in K statements: status strings, token digests, JSON keys (`rn/sql/runner/*.sql`), and `dc/sql/plan_insert.sql:17` on a digest. None on an identifier.
- No CHECK on any K table tests a UUID version (correct per SQL-ID in `.orly/standards/domains/sql.md`).
- Nil-UUID paging floor as a literal: `tc/sql/maintenance_candidates.sql:5`, `dc/sql/object_ids.sql:19,25`. Not a cast; `($3 IS NULL OR id > $3)` says the same without the literal.

| table.column | type | minted by | v7? | TEXT id or cast? | verdict |
|---|---|---|---|---|---|
| `runner.checkpoints.id` | UUID | `tc/allocation.rs:88`, `dc/plan.rs:206` | yes | no | adheres |
| `runner.checkpoints.turn_id` / `durable_task_id` / `fleet_id` / `workspace_id` | UUID | owning areas (thread, fleet, identity) | owner area | no | adheres here |
| `runner.checkpoints.owner_run_id` | UUID | `thread.runs.id`, copied by the guard | owner area | no | adheres |
| `runner.checkpoints.parent_checkpoint_id` / `expected_head_checkpoint_id` / `checkpoint_base_id` | UUID | copies of ids above | yes | no | adheres |
| `runner.checkpoints.page_ids` | UUID[] | `tc/allocation.rs:89`, `dc/plan.rs:193` | yes | no | adheres |
| `runner.checkpoints.covered_fold_ids` | UUID[] | fold ids, thread area | owner area | no | adheres |
| `runner.checkpoints.repository` | TEXT | `format!("api:{fleet}")` `dc/plan.rs:290`; `github:<id>` `dc/plan.rs:298` | n/a | **yes**: `api:<fleet uuid>` | **fails** for API-only tasks (KS5); the GitHub form is external and fine |
| `runner.checkpoint_bases.id` | UUID | `dc/base.rs:95` | yes | no | adheres |
| `runner.checkpoint_bases.repository` | TEXT | GitHub only (a base needs `commit_oid`, `dc/base.rs:65-72`) | n/a | external | adheres |
| `runner.checkpoint_bases.page_ids` | UUID[] | `dc/plan.rs:193` | yes | no | adheres |
| `runner.checkpoint_pages.id` | UUID | same page ids | yes | no | adheres |
| `runner.checkpoint_pages.checkpoint_id` / `checkpoint_base_id` | UUID | copies | yes | no | adheres |
| `runner.checkpoint_objects.id` | UUID | `dt/storage/registration.rs:46` | yes | no | adheres |
| `runner.checkpoint_objects.owner_checkpoint_id` / `owner_run_id` | UUID | copies | yes | no | adheres |
| `runner.checkpoint_objects.repository` | TEXT | `format!("turn:{}")` `tc/files.rs:56`, `tc/pages.rs:229`, `rec/turn/session.rs:45`; `api:<fleet>` and `github:<id>` from the plan | n/a | **yes**: `turn:<turn uuid>`, `api:<fleet uuid>` | **fails** (KS5) |
| `runner.checkpoint_objects.content_identity` | TEXT | digest | n/a | digest | adheres |
| `runner.checkpoint_object_refs.checkpoint_object_id` / `checkpoint_id` / `checkpoint_base_id` / `workspace_id` | UUID | copies | yes | no | adheres |
| `runner.checkpoint_pins.id` | UUID | `tc/pins.rs:81,164`, `dc/pins.rs:44` | yes | no | adheres |
| `runner.checkpoint_pins.operation_id` | UUID | runner, `rec/turn/mod.rs:74` (`Entropy::new().uuid7`); parsed by `Uuid7::parse` at `tc/guard.rs:176-178` | yes | wire text, parsed once at the edge | adheres |
| `runner.checkpoint_pins.owner_run_id` | UUID | copy | owner area | no | adheres |
| `runner.checkpoint_purges.checkpoint_object_id` | UUID | copied by the delete trigger, `schema/20261122090500_runner_checkpoint_objects.sql:45-56` | yes | no | adheres |
| `runner.checkpoint_purges.bucket_reference` | TEXT | sha256, `dt/storage/mod.rs:82-89` | n/a | digest | adheres |
| `runner.runners.id` | UUID | `rn/store.rs:117` | yes | no | adheres |
| `runner.runners.connection_id` | UUID | `rn/capacity/authority/mod.rs:233` | yes | no | adheres |
| `runner.runners.host_id` / `token_hash` | TEXT | external host name; digest | n/a | external, digest | adheres |
| `runner.runners.tenant_id` / `decision_platform_model_id` | UUID | owning areas | owner area | no | adheres |
| `runner.history.id` | UUID | `rn/store.rs:118`, `rn/heartbeat/mod.rs:239-240`, `rn/admin.rs:68-69`, `rn/silence.rs:79,148` | yes | no | adheres |
| `runner.decision_calls.id` / `assessment_id` | UUID | `dt/decision/allocate.rs:59-60` | yes | no | adheres |
| `runner.decision_calls.operation_id` | UUID | runner | unverified: the runner's minting site; settle in the runner's decision client | no | adheres on the daemon side |
| `runner.decision_calls` opaque ids (`original_runner_id`, `original_run_id`, `source_turn_id`, `fleet_id`, `workspace_id`, `tenant_id`, `durable_task_id`, `platform_model_id`, `decision_revision_id`, `retry_of_decision_call_id`) | UUID | copies | owner area | no | adheres |
| `runner.decision_calls.assessment_key` | TEXT | `format!("task/{task}/{generation}/group/{action_group_id}")` plus `/<sha256>`, `dt/decision/context.rs:78-92` | n/a | **yes**: the task id inside a path string, matched by `LIKE` at `dt/decision/sql/block_profile_switch.sql:4` | **fails** (KS5) |
| `runner.decision_payloads.decision_call_id` and scope ids | UUID | copies | yes | no | adheres |
| `thread.turns.head_checkpoint_id` | UUID | copy of `runner.checkpoints.id` | yes | no | adheres |
| `fleet.durable_tasks.checkpoint_id` | UUID | copy | yes | no | adheres |
| `thread.replay_receipts.scope` (shared table, written by both owners) | TEXT | `format!("{workspace}:turn:{turn}:checkpoint")` `tc/mod.rs:52-54`; `format!("{workspace}:durable_task:{task}:checkpoint")` `dc/mod.rs:58-60` | n/a | **yes**: two minted ids in a primary-key string | **fails** (KS4) |
| `thread.replay_receipts.operation_id` / `resource_id` | UUID | runner uuid7 (`rec/turn/mod.rs:74`, `rec/capture.rs:55-57`); checkpoint id | yes | no | adheres |

Identifiers inside JSON, seen while tracing:

- `thread.runs.decision_snapshot` (JSONB) carries the decision revision id, read back and bound as `uuid` at `dt/decision/ownership.rs:181` and compared whole at `dt/decision/sql/issue.sql:45`. The table belongs to the thread area; flagged there.
- A task page body lists history object ids as strings, parsed by `Uuid7::parse` at `dc/manifest.rs:159-164`. The body is digest-bound manifest content, so the ids stay text inside it by design.
- unverified: whether `profile_snapshot`, `price_snapshot` and `context_snapshot` on `runner.decision_calls` embed minted ids; `dt/decision/compile.rs` settles it.

Clock used for the id timestamp differs by owner: the turn owner mints from a database clock read (`tc/allocation.rs:87-89`, `tc/pins.rs:81`), the task owner from the daemon clock (`dc/plan.rs:206`, `dc/pins.rs:44`). Both are version 7; see KS3.

## 3. Foreign-key validity

| constraint | columns → referenced | on delete | valid? | issue |
|---|---|---|---|---|
| `runner.checkpoints.turn_id` (inline) | `turn_id` → `thread.turns(id)` | CASCADE | yes | served by `uq_checkpoints_turn_id_generation` (`schema/20261122090200_runner_checkpoints.sql:81`) |
| `runner.checkpoints.fleet_id` (inline) | `fleet_id` → `fleet.fleets(id)` | CASCADE | yes | **redundant**: the turn and task cascades already reach every row; costs `idx_checkpoints_fleet_id` (`:88`) on each insert (KS2, KS6) |
| `runner.checkpoints.workspace_id` (inline) | `workspace_id` → `identity.workspaces(id)` | CASCADE | yes | served by `uq_checkpoints_workspace_id_id` (`:60`); a third cascade path, kept because composite keys target `(workspace_id, id)` |
| `fk_checkpoints_durable_task` | `(durable_task_id, fleet_id, workspace_id)` → `fleet.durable_tasks(id, fleet_id, workspace_id)` | CASCADE | yes | proves scope; served by `uq_checkpoints_durable_task_id_generation` (`:82`) |
| `fk_checkpoints_base` | `(checkpoint_base_id, workspace_id, repository)` → `runner.checkpoint_bases(id, workspace_id, repository)` | no action | yes | served by `idx_checkpoints_checkpoint_base_id` (`:90`) |
| `fk_checkpoints_parent` | `(parent_checkpoint_id, workspace_id)` → `runner.checkpoints(id, workspace_id)` | no action | yes, **weak** | proves same workspace, not same owner. A chain crossing owners would make an owner's cascade fail. The application keeps chains inside one owner (`tc/plan.rs:53`, `dc/plan.rs:131-133`). Retention depends on its violation (`tc/maintenance.rs:130`) |
| `fk_turns_head_checkpoint` | `thread.turns(head_checkpoint_id, id)` → `runner.checkpoints(id, turn_id)` | SET NULL (`head_checkpoint_id`), deferred | yes | lookup served by the turns primary key; moves with KS1 |
| `fk_durable_tasks_checkpoint` | `fleet.durable_tasks(checkpoint_id, id)` → `runner.checkpoints(id, durable_task_id)` | SET NULL (`checkpoint_id`), deferred | yes | served by the tasks primary key |
| `runner.checkpoint_pages.checkpoint_id` | → `runner.checkpoints(id)` | CASCADE | yes | served by the partial unique on `(checkpoint_id, page_number)` |
| `runner.checkpoint_pages.checkpoint_base_id` | → `runner.checkpoint_bases(id)` | CASCADE | yes | served by the partial unique on `(checkpoint_base_id, page_number)` |
| `runner.checkpoint_objects.workspace_id` | → `identity.workspaces(id)` | CASCADE | yes | served by `uq_checkpoint_objects_workspace_id_id`; each cascaded row records its purge through the trigger, by design |
| `fk_checkpoint_object_refs_object` | `(checkpoint_object_id, workspace_id)` → `runner.checkpoint_objects(id, workspace_id)` | CASCADE | yes | served by `idx_checkpoint_object_refs_object` |
| `fk_checkpoint_object_refs_checkpoint` | `(checkpoint_id, workspace_id)` → `runner.checkpoints(id, workspace_id)` | CASCADE | yes | served by `uq_checkpoint_object_refs_checkpoint` |
| `fk_checkpoint_object_refs_base` | `(checkpoint_base_id, workspace_id)` → `runner.checkpoint_bases(id, workspace_id)` | CASCADE | yes | served by `uq_checkpoint_object_refs_base` |
| `runner.checkpoint_pins.checkpoint_id` | → `runner.checkpoints(id)` | CASCADE | yes | served by `uq_checkpoint_pins_operation` (leads with `checkpoint_id`) |
| `runner.checkpoint_bases.workspace_id` | → `identity.workspaces(id)` | CASCADE | yes | **unindexed for retired rows**: the only index leading with `workspace_id` is partial (`uq_checkpoint_bases_live`, `schema/20261122090100_runner_checkpoint_bases.sql:26-27`), so a workspace delete scans the table |
| `runner.runners.decision_platform_model_id` | → `model.platform_models(id)` | RESTRICT | yes | partial index serves |
| `runner.runners.tenant_id` | → `identity.tenants(id)` | CASCADE | yes | partial index serves |
| `runner.history.runner_id` | → `runner.runners(id)` | CASCADE | yes | two indexes lead with `runner_id` |
| `runner.decision_calls.retry_of_decision_call_id` | → `runner.decision_calls(id)` | no action | yes | `uq_decision_calls_retry`; the table grants no DELETE, so it never fires |
| `fk_decision_payloads_call_scope` | `(decision_call_id, fleet_id, workspace_id, tenant_id)` → `runner.decision_calls(id, …)` | no action | yes | primary key serves |
| `fk_decision_payloads_fleet_scope` | `(fleet_id, workspace_id, tenant_id)` → `fleet.fleets(id, …)` | CASCADE | yes | `idx_decision_payloads_fleet` |
| `fk_decision_payloads_durable_task_scope` | `(durable_task_id, fleet_id, workspace_id)` → `fleet.durable_tasks(id, …)` | CASCADE | yes | partial index serves |

Foreign keys that are absent:

| column | verdict |
|---|---|
| `runner.checkpoints.owner_run_id`, `runner.checkpoint_pins.owner_run_id`, `runner.checkpoint_objects.owner_run_id` | Correctly absent: `thread.runs` rows are deletable history (`schema/20261108123200_thread_runs.sql:67`). **Finding:** none of the three slot comments says so (`schema/20261122090200_runner_checkpoints.sql:1-3`, `20261122090700_runner_checkpoint_pins.sql:1-7`, `20261122090500_runner_checkpoint_objects.sql:1-5`), and SQL-FKNAME asks for the reason in the comment. One-form repair: add the sentence |
| `runner.checkpoint_objects.owner_checkpoint_id` | Absent and explained (`20261122090500_runner_checkpoint_objects.sql:2-3`) |
| `runner.checkpoint_purges.checkpoint_object_id` | Absent by design: the object row is gone when the purge exists |
| `runner.decision_calls` opaque ids | Absent by design: settled calls outlive what they name |
| Turn-owned checkpoints, scope proof | **Missing.** A task-owned row proves `(task, fleet, workspace)` with one composite key; a turn-owned row has three unrelated single-column keys, so nothing in the schema says the turn belongs to the fleet named beside it. Proving it needs `UNIQUE (id, thread_id, workspace_id)` on `thread.turns`, one more index on the hottest table. Not recommended; `tc/sql/plan_insert.sql` binds the guard's own scope |
| Same-owner parent | Could exist at no index cost: `(parent_checkpoint_id, turn_id)` → `(id, turn_id)` and `(parent_checkpoint_id, durable_task_id)` → `(id, durable_task_id)`, both targets already unique (`20261122090200_runner_checkpoints.sql:57-58`). One key under KS2; see KS6 |

Inbound keys to `runner.runners` from other areas are valid and indexed: `thread.threads.last_runner_id` SET NULL (`schema/20261108123650_thread_threads.sql:9,27`), `thread.runs.runner_id` SET NULL (`schema/20261108123200_thread_runs.sql:10,50-57`).

## 4. Normalization verdict per table

| table | verdict | why, with the statement it saves or costs |
|---|---|---|
| `runner.checkpoints` | leave | One table for two owners is why pages, pins, refs and the chain walk exist once. `page_ids` repeats the order `checkpoint_pages.page_number` already holds (cross-checked at `dc/manifest.rs:129-131`); keeping it saves one pages read on every plan load. The file is at 100 lines, the SQL-SLOT cap |
| `runner.checkpoint_bases` | leave | A base is shared by tasks; no statement to save |
| `runner.checkpoint_pages` | leave | Row per page is right; the cost is one command per page, which is a statement problem (K5) |
| `runner.checkpoint_purges` | normalize | A completed row has no reader in `src/` (only `dc/sql/purge_claim.sql` and `purge_complete.sql` touch the table). Delete on completion, drop `completed_at` (KS6) |
| `runner.checkpoint_objects` | leave | Content-addressed and shared; scope column typed by KS5 |
| `runner.checkpoint_object_refs` | leave | Pure edge table; its two partial uniques are its key |
| `runner.checkpoint_pins` | leave, one shape | Two pin shapes share the table, one per owner (`schema/20261122090700_runner_checkpoint_pins.sql:4-7`); KS2 keeps one. Released reader pins stay until their checkpoint goes; see K8 |
| `runner.runners` | leave | `last_seen_at` and `updated_at` are in no index (`schema/20261108123100_runner_runners.sql:68-78`), so a beat updates in place. `durable_tasks_enabled … DEFAULT true` (`:47`) is the one DEFAULT in area K; the insert binds the column (`rn/sql/runner/insert_runner_with_history.sql:9`), so the default can go |
| `runner.history` | leave | Append-only event log |
| `runner.decision_calls` | leave | Financial history without foreign keys by design; `assessment_key` typed by KS5 |
| `runner.decision_payloads` | leave | The one-to-one split is deliberate: private bytes cascade with the fleet, the call row stays. `issue.sql:105-135` already inserts both in one statement |
| `thread.turns` (`head_checkpoint_id`, `next_checkpoint_generation`) | normalize | Every save rewrites the turn row, and `idx_turns_id_recovering` (`schema/20261108125100_thread_turns.sql:110-111`) puts the counter in an index predicate. The owner table removes both (KS1) |
| `fleet.durable_tasks` (`checkpoint_id`, `checkpoint_sequence`, `checkpoint_cleanup_at`) | normalize | Same shape as the turn's: every Plan and every Commit rewrites the task row and moves `checkpoint_cleanup_at`, an indexed column (`dc/sql/plan_insert.sql:2-4`, `dc/sql/durable_task_checkpoint.sql`, `schema/20261108125000_fleet_durable_tasks.sql:77-78`). Same owner table (KS1) |
| `runner.checkpoints` owner columns | merge | `turn_id` and `durable_task_id` become one `owner_id`; 11 indexes become 7 (KS2) |
| `thread.threads`, task owner row | denormalize one fact | The save-refusal marker (K4): saves one statement and one JSON walk per Commit |
| `thread.replay_receipts` | normalize for checkpoints | A checkpoint's retry key moves onto its checkpoint row (KS4); the table keeps the fleet-create keys |

### Statement size: every checkpoint statement, by line count

Counted with `wc -l`; 99 files, 703 lines, 40,059 bytes. Lines run to 135 and 140 characters, so line counts flatter the size.

Turn owner, `tc/sql/`, 39 files, 325 lines, 17,227 bytes:

```
lock_run 35             validate_folds 31       retire_ready 29         maintenance_candidates 28
objects_scope 18        abandon_stale 15        head_object 15          ready_count 12
maintenance_operations 11  pin_renew 10         maintenance_lock_plans 9   plan 9
plan_insert 9           pin_insert 8            reader_pin 8            writer_pin 7
adopt_folds 6           maintenance_delete 6    lock_turn 5             maintenance_head 5
pin 5                   commit 4                head 4                  head_allocate 4
pending 4               abandon 3               head_swap 3             operation_replay 3
pin_release 3           refs_insert 3           root 3                  head_insert 2
operation_insert 2      fresh_clock 1           maintenance_lock_head 1 maintenance_lock_pins 1
page_read 1             page_write 1            reader_capacity 1
```

Task owner, `dc/sql/`, 60 files, 378 lines, 22,832 bytes:

```
object_ids 27           retention_delete 26     plan_insert 22          objects_scope 19
plan 14                 chain_links 13          chain_pages 13          chain_page 12
pin_insert 12           page_read 11            retention_next 11       objects_accept 9
objects_insert 9        pin_renew 9             retention_abandon 9     objects_supersede 8
purge_claim 8           objects_complete 7      objects_content 7       pin 6
retire_lock_tasks 6     retire_lock_turns 6     base_existing 5         base_selected 5
history 5               live_pin 5              objects_attach 5        orphan_tombstone 5
orphans 5               pin_live_now 5          base_orphans 4          descriptors 4
objects_protect 4       pages_complete 4        plan_pin 4              retention_durable_tasks 4
abandon_capture 3       base_delete 3           base_insert 3           base_pages_allocate 3
pages_allocate 3        parent_base 3           pin_replace 3           plan_ready 3
plan_replay 3           retire_unfinished_base 3  base_ready 2          durable_task_checkpoint 2
orphan_delete 2         orphan_lock 2           plan_bytes 2            purge_complete 2
durable_task_target 1   lock_storage 1          lock_workspace 1        page_write 1
pin_release 1           retire_bases 1          retire_checkpoints 1    retire_objects 1
```

Guard statements both owners lean on, `dt/sql/`: `run` 34, `read` 26, `lock_durable_task` 16, `lock_scope` 7, `lock_issue_scope` 7, `lock_thread` 5, `run_scope` 3, `lock_scope_thread` 2. Runner statements, `rn/**/*.sql`: 42 files, 424 lines; the largest is `sql/runner/heartbeat_with_transition_history.sql` at 41.

### Near-duplicates between the turn and task owners

Method: comments stripped, whitespace collapsed, parameter numbers erased, then `difflib.SequenceMatcher` ratio over every turn file against every task file. 41 pairs score 0.60 or more; 13 score 0.74 or more. Read by hand, **18 verbs exist once per owner**:

| # | turn file (lines) | task file (lines) | ratio | what differs |
|---|---|---|---|---|
| 1 | `operation_replay` (3) | `plan_replay` (3) | 0.92 | a column alias |
| 2 | `objects_scope` (18) | `objects_scope` (19) | 0.90 | task adds `OR r.checkpoint_base_id = $4` |
| 3 | `page_write` (1) | `page_write` (1) | 0.87 | turn adds `AND checkpoint_id = $2` |
| 4 | `head_object` (15) | `objects_scope` (19) | 0.82 | same chain walk, one object instead of a set |
| 5 | `pin` (5) | `pin` (6) | 0.81 | which nullable column marks the owner |
| 6 | `writer_pin` (7) | `plan_pin` (4) | 0.79 | ordering, lock |
| 7 | `pin_release` (3) | `pin_release` (1) | 0.75 | the turn's checks run and fence; the task's does not |
| 8 | `commit` (4) | `plan_ready` (3) | 0.74 | the columns sealed |
| 9 | `reader_pin` (8) | `live_pin` (5) | 0.61–0.73 | keyed by operation or by kind |
| 10 | `pin_insert` (8) | `pin_insert` (12) | below 0.60 | where the deadline comes from |
| 11 | `pin_renew` (10) | `pin_renew` (9) | below 0.60 | clock bound or read inline |
| 12 | `plan` (9) | `plan` (14) | below 0.60 | owner columns |
| 13 | `plan_insert` (9) | `plan_insert` (22) | below 0.60 | the task's also writes the receipt and the sequence |
| 14 | `operation_insert` (2) | receipt insert inside `plan_insert.sql:21` | n/a | separate statement or folded |
| 15 | `abandon_stale` (15) | `abandon_capture` (3) | below 0.60 | the turn's reads the clock after the lock |
| 16 | `refs_insert` (3) | `objects_attach` (5) | below 0.60 | array unnest or select |
| 17 | `page_read` (1) | `page_read` (11), `pages_complete` (4) | 0.74 | own pages or chain and base |
| 18 | `lock_run` (35) | `dt/sql/run.sql` (34) | n/a | same run lock and answer walk |

Copies inside one owner or across the tree:

- The recursive parent-chain walk (`WITH RECURSIVE … c.parent_checkpoint_id`) is written in 10 files: turn `objects_scope`, `head_object`, `ready_count`; task `objects_scope`, `chain_links`, `chain_pages`, `chain_page`, `page_read`, `object_ids`, `retention_delete`.
- The answer walk (`CYCLE id SET is_cycle USING path`) is written in 8 files: `tc/sql/lock_run.sql`, `dt/sql/run.sql`, `dt/sql/replay_run.sql`, `dt/decision/sql/context.sql`, `issue.sql`, `semantic_owner.sql`, `run/select_origin_turn.sql`, `run/sql/history/select_access_asking_turn.sql`.
- Task `base_pages_allocate` and `pages_allocate` score 0.99; `live_pin`, `pin` and `plan_pin` 0.88–0.92; `retire_lock_turns` and `retire_lock_tasks` 0.87; `lock_workspace` and `lock_storage` 0.91.
- Runner `capacity/sql/lock_host.sql` and `share_host.sql` are 12 lines each and differ in the last line (`FOR UPDATE`, `FOR SHARE`).
- Already shared by both owners, one file each: `PAGES_ALLOCATE`, `OBJECTS_INSERT`, `DESCRIPTORS`, `PLAN_BYTES` (`dc/mod.rs:35-37`), `objects_content.sql` and `objects_protect.sql` (`tc/objects.rs:177-179,271-273`), the turn's `abandon.sql` (`dc/objects.rs:129`), `lock_storage`, `objects_accept`, `objects_supersede`, and the chain module (`dc/chain.rs`).

## 5. Proposals

Round-trip totals today, each re-derived from the callers:

| command | RT | of which lone clock reads | source |
|---|---|---|---|
| Empty turn guard (open and close) | 10 | 2 | `tc/guard.rs:53-107` |
| Resume at assignment, no head / head | 12 / 15 | 3 / 3 | `tc/head.rs:26-47` |
| Turn Begin, API-only, first save | 26 | 6 | `tc/plan.rs:25-66` |
| Turn Commit, API-only | 23 | 6 | `tc/commit.rs:28-61,205-236` |
| Turn Read / Adopt / PinRelease / PinRenew | 20 / 17 / 15 / 17 | 5 / 5 / 3 / 5 | `tc/restore.rs:18-93`, `tc/pins.rs:180-227` |
| Turn file command, open and close | 16 | 5 | `tc/files.rs:23-81` |
| Turn Objects / Uploads / Authorize | 26 / 21 / 19 | 6 / 6 / 6 | `tc/objects.rs:34-121`, `tc/transfer.rs:39-80` |
| Turn PageWrite / PageRead, per page | 20 / 17 | 6 / 5 | `tc/pages.rs:41-130` |
| Turn Commit with files | 23 + 3 per page | 6 + 1 per page | `tc/manifest.rs:10-48` |
| Task command, open and close | 10 | 0 | `dc/guard.rs:23-82`, `dt/guard.rs:77-120`, `dt/execution.rs:44-87` |
| Task Plan, API-only target, first save | 20 | 0 | `dc/plan.rs:31-118` |
| Task Objects / Uploads / PageWrite / PinRenew | 19 / 14 / 14 / 12 | 0 | `dc/objects.rs:29-105`, `dc/transfer/mod.rs:43-119`, `dc/page.rs:32-83`, `dc/pins.rs:74-147` |
| Task Commit, one page, no parent | 22 | 0 | `dc/commit.rs:26-148`, `dc/manifest.rs:30-104` |
| Heartbeat, steady | 3 | 0 | `rn/heartbeat/mod.rs:97-236` |

## 5a. Structural refactors

The checkpoint tables are shared by two owners, a turn and a durable task, yet almost everything above them is built twice: two guards, two head locations on two wide parent rows, two retention designs, two pin shapes, two receipt writers, two daemon modules (`tc/`, 21 files, 3,245 lines; `dc/`, 21 files, 3,302 lines; counted with `wc -l`, tests excluded). The six proposals below change the shape so that the second copy has nothing to hang on. Suggested order: KS1, KS3, KS2, KS4, then KS5 and KS6 in any order.

```
BEFORE                                                AFTER
thread.turns                 fleet.durable_tasks      thread.turns      fleet.durable_tasks
  head_checkpoint_id ─┐        checkpoint_id ─┐            │ cascade          │ cascade
  next_checkpoint_    │        checkpoint_    │            └────────┬─────────┘
    generation        │          sequence     │                     ▼
  idx_turns_id_       │        checkpoint_    │        runner.checkpoint_owners   (id = the turn's or the task's)
    recovering        │          cleanup_at   │          head_checkpoint_id · next_generation · cleanup_at
                      ▼        idx_…_cleanup  ▼                     │ owner_id
              runner.checkpoints                                    ▼
                turn_id | durable_task_id  (one-owner CHECK)  runner.checkpoints   (7 indexes · operation_id)
                fleet_id (key + index) · 11 indexes             ├ runner.checkpoint_pages
                ├ pages  ├ pins (two shapes)  └ refs ─► objects ├ runner.checkpoint_pins   (one shape)
thread.replay_receipts                                          └ runner.checkpoint_object_refs ─► runner.checkpoint_objects
  scope TEXT = "<workspace>:turn:<turn>:checkpoint"                                                  (scope_id | repository)
two guards · two sweeps · 99 statement files                 one guard · one sweep · about 60 statement files
```

### KS1. One owner row holds the checkpoint head for turns and tasks
Path and frequency: every turn save and every task save (allocate a generation, move the head); every sweep tick (5 minutes, `dc/maintenance/mod.rs:20`)
BEFORE  (`tc/allocation.rs:12-29,70-87`, `tc/commit.rs:155-158`, `dc/plan.rs:211`, `dc/commit.rs:133`)
```
  #  statement file                     touches                       lock / write            RT
     turn, first API-only save, head state only
  1  tc/sql/head_insert.sql             thread.turns                  UPDATE, not heap-only    1
  2  tc/sql/head.sql                    thread.turns                  FOR NO KEY UPDATE        1
  3  tc/sql/fresh_clock.sql             –                             –                        1
  4  tc/sql/head_allocate.sql           thread.turns                  UPDATE, not heap-only    1
  5  tc/sql/head.sql          (Commit)  thread.turns                  FOR NO KEY UPDATE        1
  6  tc/sql/fresh_clock.sql   (Commit)  –                             –                        1
  7  tc/sql/head_swap.sql     (Commit)  thread.turns                  UPDATE                   1
     task save
  8  dc/sql/plan_insert.sql:1-4         fleet.durable_tasks           UPDATE, not heap-only    (inside the plan insert)
  9  dc/sql/durable_task_checkpoint.sql fleet.durable_tasks           UPDATE, not heap-only    1
     sweeps
 10  tc/sql/maintenance_candidates.sql  thread.turns, every recovering turn, 100 a tick        1 per tick
 11  dc/sql/retention_durable_tasks.sql fleet.durable_tasks by deadline                        1 per tick
  Σ  turn: 5 statements + 2 clock reads · 7 RT · 3 new versions of the turn row · up to 24 index entries
     task: 2 new versions of the task row per save, each moving an indexed column
```
The counter sits in the predicate of `idx_turns_id_recovering` (`schema/20261108125100_thread_turns.sql:110-111`), and Postgres counts a predicate column as indexed when it decides whether an update can be heap-only. So rows 1 and 4 each write a new entry into every index the turn row is in, up to 12 (`thread_turns.sql:9,69,70,84-113`). The task's `checkpoint_cleanup_at` is an index key (`schema/20261108125000_fleet_durable_tasks.sql:77-78`), same effect.
unverified: the measured heap-only ratio; `pg_stat_user_tables.n_tup_hot_upd` for `thread.turns` across a save loop in the integration lane settles it.
AFTER
```
  runner.checkpoint_owners                       (new slot file, before runner.checkpoints)
    id                  UUID PRIMARY KEY          -- the turn's id or the task's id
    turn_id             UUID REFERENCES thread.turns (id) ON DELETE CASCADE
    durable_task_id     UUID
    fleet_id            UUID NOT NULL
    workspace_id        UUID NOT NULL
    head_checkpoint_id  UUID
    next_generation     BIGINT NOT NULL CHECK (next_generation > 0)
    cleanup_at          TIMESTAMPTZ(3)
    created_at, updated_at
    fk  (durable_task_id, fleet_id, workspace_id) → fleet.durable_tasks (id, fleet_id, workspace_id) ON DELETE CASCADE
    ck  num_nonnulls(turn_id, durable_task_id) = 1
    ck  id = COALESCE(turn_id, durable_task_id)
    idx (cleanup_at, id) WHERE cleanup_at IS NOT NULL
    fk  (head_checkpoint_id, id) → runner.checkpoints (id, owner_id) ON DELETE SET NULL (head_checkpoint_id), deferred

  #  statement file          touches                    lock / write                         RT
  1  owner_allocate.sql      runner.checkpoint_owners   INSERT on the first save, else UPDATE  1
  2  owner_swap.sql          runner.checkpoint_owners   UPDATE, compare-and-swap on the head   1
  Σ  2 statements · 2 RT · 0 writes to thread.turns · task row written once (its resource_version) · 2 versions of a two-index row
     sweeps: one owners_due.sql over (cleanup_at, id) for both owners
```
ASCII flow:
```
before  save ─► UPDATE thread.turns ×3 (12 indexes)        sweep ─► page thread.turns  +  page fleet.durable_tasks
after   save ─► runner.checkpoint_owners ×2 (2 indexes)    sweep ─► page runner.checkpoint_owners by cleanup_at
```
Bloat: head state for one feature lives on two wide parent rows and is read, locked and written through 11 statements and fragments (`head`, `head_insert`, `head_allocate`, `head_swap`, `maintenance_head`, `maintenance_lock_head`, `maintenance_candidates`: 7 turn files, 47 lines; the task's counter fragment, `durable_task_checkpoint`, `retention_next`, `retention_durable_tasks`). The turn sweep visits every turn that saved in the last seven days on every pass; the task sweep already pages by deadline. Two cycle-closing `ALTER TABLE` statements (`schema/20261122090200_runner_checkpoints.sql:94-100`).
Saving: −5 RT per API-only turn save on head state (7 to 2); 3 turn-row versions and up to 24 index entries per save become 0; `thread.turns` loses 2 columns, 1 CHECK, 1 index, 1 foreign key; `fleet.durable_tasks` loses 3 columns, 1 CHECK, 1 index, 1 foreign key; 11 statements and fragments become 5
FK check: `fk_turns_head_checkpoint` and `fk_durable_tasks_checkpoint` are deleted; the owner row carries one head key of the same form (SET NULL on the head column, deferred), so one cycle-closing ALTER remains. The task's composite scope key moves from `runner.checkpoints` to the owner row unchanged. All valid
UUIDv7: no new identifier is minted; `id` is the turn's or the task's own `uuid`, pinned by a CHECK the way `thread.threads` pins `id = fleet_id` (`schema/20261108123650_thread_threads.sql:16`). Adheres
Why safe / risk: medium. The owner row is locked `FOR NO KEY UPDATE` after the turn or task row, where `head.sql` locks today, and the head still moves only when it equals the expected one (`tc/sql/head_swap.sql`). Assignment's test at `run/sql/run/assign_turn_head.sql:76` becomes a primary-key probe on the owner table; it already holds the turn row, which every guard takes first, so no head moves under it. The task snapshot (`dt/sql/read.sql`) joins the owner row by primary key for `checkpoint_id`
Test: new `owner_row_takes_the_head_writes` in `rustd/crates/daemon/afd_fleet/tests/integration_turn_checkpoints/allocation.rs`: open a `Window` over Begin and Commit, assert `ran.calls_containing("UPDATE thread.turns") == 0`; twin in `integration_durable_tasks/decisions/checkpoint.rs` asserting one `UPDATE fleet.durable_tasks`
Sign-off: ☐ yes ☐ no

### KS2. One checkpoint implementation: `owner_id` on every row, one statement per verb
Path and frequency: every checkpoint command of either owner; every change an engineer makes to checkpoints, today made twice
BEFORE  (`tc/store.rs:86-174` for the turn's twelve actions; `dc/plan.rs:31`, `dc/objects.rs:29`, `dc/transfer/mod.rs:43,121,187`, `dc/page.rs:32,85`, `dc/pins.rs:74`, `dc/commit.rs:26` for the task's)
```
  #  what exists twice                  turn                                  task
  1  owner column on runner.checkpoints turn_id                               durable_task_id   (+ ck_checkpoints_one_owner)
  2  generation and pending uniques     uq_…_turn_id_generation, _pending     uq_…_durable_task_id_generation, _pending
  3  head-key target                    uq_checkpoints_id_turn_id             uq_checkpoints_id_durable_task_id
  4  guard                              tc/guard.rs, 7 statements             dt/guard.rs + dt/execution.rs, 6 statements
  5  plan insert, load, ready           plan_insert 9, plan 9, commit 4       plan_insert 22, plan 14, plan_ready 3
  6  receipts                           operation_insert, operation_replay    receipt inside plan_insert, plan_replay
  7  pins                               pin, writer_pin, reader_pin,          pin, plan_pin, live_pin, pin_replace,
                                        pin_insert, pin_renew, pin_release    pin_insert, pin_renew, pin_release, pin_live_now
  8  pages                              page_write, page_read                 page_write, page_read, pages_complete, chain_page(s)
  9  object scope and edges             objects_scope, refs_insert            objects_scope, objects_attach
 10  retention                          retire_ready in Begin; a savepoint    retention_abandon, retention_delete (one set
                                        per generation in the sweep           delete), retention_next
 11  deadline clock                     database (lone statements)            daemon (`dc/guard.rs:66,67,77`)
 12  host lock                          FOR SHARE on runner.runners           none
  Σ  99 statement files · 703 lines · 42 daemon files · 6,547 lines · 11 indexes on runner.checkpoints ·
     7–9 index entries per checkpoint insert · 3 unique indexes and 2 shapes on runner.checkpoint_pins
```
AFTER
```
  runner.checkpoints
    owner_id UUID NOT NULL REFERENCES runner.checkpoint_owners (id) ON DELETE CASCADE     -- replaces turn_id, durable_task_id, fleet_id
    uq (id, owner_id) · uq (workspace_id, id) · uq (owner_id, generation) · uq (owner_id) WHERE pending
    fk_checkpoints_parent (parent_checkpoint_id, owner_id) → (id, owner_id)              -- same owner, proven
    owner-specific groups stay as nullable groups: the turn's root and folds, the task's cursors, mode and base;
    the CHECKs that say "turn only" test the task group's absence (durable_task_generation IS NULL)
  runner.checkpoint_pins: one shape, keyed by operation_id for both owners
  one statement per verb, keyed by checkpoint id or owner id; the owner's kind appears only in the guard
  Σ  about 60 statement files · 7 indexes on runner.checkpoints · 5–7 index entries per insert · one custody module, two thin owner adapters
```
The count of 60 is the sum of the verbs that remain: guard 2, owner 4, plan 4, pins 5, pages 5, objects 12, chain 1, bases 8, retention 4, folds 2, sweeps 6, key retirement 5, history 1, head object 1. It is an estimate.
ASCII flow:
```
before  turn action ─► tc/ (39 statements) ─┐                 after  turn action ─┐
                                            ├─► seven tables                      ├─► owner adapter ─► custody (about 60 statements) ─► seven tables
        task call   ─► dc/ (60 statements) ─┘                        task call  ──┘
```
Bloat: 18 verbs written once per owner (section 4); the parent-chain walk copied into 10 files, which one SQL function `runner.checkpoint_chain(uuid)` replaces; behaviour that drifted between the copies with no stated reason: the task's `pin_release.sql` checks neither run nor fence where the turn's checks both; the task judges deadlines by the daemon's clock; only the turn locks the host; the turn retires generations with a savepoint per row and catches the foreign-key error (`tc/maintenance.rs:105-141`) where the task deletes a set (`dc/sql/retention_delete.sql`); 2 ready generations for a turn (`tc/mod.rs:48`), 3 for a task (`dc/mod.rs:73`), neither number tied to a forcing limit
Saving: about 39 statement files; 4 indexes and 2 index entries per checkpoint insert; every later statement trim lands once and reaches both owners (K2, K3, K5, K6 are turn counts; the task gets the same cuts for free)
FK check: `turn_id` and `fk_checkpoints_durable_task` leave `runner.checkpoints` (they live on the owner row, KS1); `owner_id` cascades from the owner; the redundant `fleet_id` key and `idx_checkpoints_fleet_id` go; the parent key now proves same owner, which closes the weak finding in section 3. Pages, pins and refs keep their keys. All valid
UUIDv7: `owner_id` is a `uuid` copy of the owner row's id. Adheres
Why safe / risk: high; it is the largest change in area K. The two guarantees today's four partial indexes give (one generation number per owner, one pending plan per owner) are kept by the two that replace them. The regression net exists: 29 files under `afd_fleet/tests/integration_turn_checkpoints/` and the `checkpoint_*` suites under `integration_durable_tasks/decisions/`. Decisions the owner must name before work starts: one retention number or two; one pin lifetime or two (`PIN` is 2 minutes for a turn, `tc/mod.rs:43`, and 30 for a task, `dc/mod.rs:65`); whether the wire keeps two shapes (turn envelope with twelve actions, task calls) or folds to one. unverified: that no task path needs the generations copied onto its pin beyond run and fence; `dc/guard.rs:53-80` settles it
Test: `afd_db/tests/integration_migrate` asserts the index list of `runner.checkpoints`; a `Window` over a turn Commit and a task Commit asserts both ran the same custody statements (`ran.statements()` equal after removing the owner adapter's)
Sign-off: ☐ yes ☐ no

### KS3. One guard statement; the lone clock read disappears
Path and frequency: every checkpoint command of either owner (a save is 2 commands at least; a files save is 5 or more)
BEFORE  (`tc/guard.rs:53-107`; `dt/guard.rs:77-120`, `dt/execution.rs:44-87`)
```
  #  statement file                         touches                              lock                 RT
     turn guard
  0  BEGIN                                                                                            1
  1  dt/sql/run_scope.sql                   thread.runs                          –                    1
  2  dt/sql/lock_scope.sql                  identity.workspaces, fleet.fleets    KEY SHARE ×2         1
  3  rn/capacity/sql/share_host.sql         runner.runners                       FOR SHARE            1
  4  dt/sql/lock_thread.sql                 thread.threads                       FOR NO KEY UPDATE    1
  5  tc/sql/lock_run.sql                    thread.runs (+ answer walk)          FOR UPDATE           1
  6  tc/sql/lock_turn.sql                   thread.turns                         FOR UPDATE           1
  7  tc/sql/fresh_clock.sql                 –                                    –                    1
  8  tc/sql/head.sql                        thread.turns, same row again         FOR NO KEY UPDATE    1
  9  tc/sql/fresh_clock.sql                 –                                    –                    1
     … the command's own statements, each lock followed by fresh_clock.sql …
  n  tc/sql/fresh_clock.sql                 –                                    –                    1
     COMMIT                                                                                           1
  Σ  9 statements before the first useful one · 10 RT to open · 2 RT to close · 7 row locks, one row twice
     task guard: BEGIN, run_scope, lock_scope, lock_thread, run.sql, lock_durable_task.sql, read.sql = 7 RT to open
     lone clock reads: Begin 6 (guard.rs:80; allocation.rs:27,66,87; pins.rs:81; guard.rs:102),
                       Commit 6 (guard.rs:80; allocation.rs:27; commit.rs:216,223,227; guard.rs:102)
```
AFTER
```
  0  BEGIN                                                                                            1
  1  guard.sql   workspace, fleet (KEY SHARE) → host (as K10 decides) → thread (NO KEY UPDATE) → run (UPDATE)
                 → task row when the run names one → turn (UPDATE) → owner row (NO KEY UPDATE)
                 → clock, read once after the last lock                                               1
     … the command's statements; a statement that waits on a lock returns clock_timestamp() itself …
     COMMIT                                                                                           1
  Σ  1 statement to open · 2 RT to open · 1 RT to close · same locks, no row twice · 0 lone clock reads
```
The form already ships: `dt/decision/sql/issue.sql:26-88` takes the workspace, fleet, thread, run, task and turn in one statement, orders the steps with `CROSS JOIN (SELECT count(*) FROM <previous step>)`, and reads the clock once after the locks (`:87-88`). The clock-after-lock pattern for single statements is `dt/sql/lock_durable_task.sql:1-10`.
ASCII flow:
```
before  BEGIN · scope · parents · host · thread · run · turn · clock · head · clock · … · clock · COMMIT
after   BEGIN · guard · … · COMMIT
```
Bloat: three statements to find and lock the parents of a row the fourth then locks; the turn row locked twice (`lock_turn.sql`, then `head.sql`); twelve `SELECT clock_timestamp()` round trips per API-only save, one of them (`tc/pins.rs:81`) only to timestamp an identifier; the task guard throws away `lock_durable_task.sql`'s deadline verdict (`dt/execution.rs:59` keeps one column) and re-reads the row
Saving: −24 RT per API-only turn save (49 to 25: Begin 26 to 14, Commit 23 to 11); −11 RT per file command (16 to 5); −5 RT per task command open (7 to 2)
FK check: none touched. The fleet and workspace KEY SHARE locks that protect the cascades are still taken first
UUIDv7: none touched; the pin's and plan's identifiers are minted from the guard's returned instant. Adheres
Why safe / risk: medium. SQL-LOCKCLOCK holds because the clock step selects from the last locking step. A step that waited re-reads its own row and re-checks its predicates on the committed version, the property `issue.sql:4-6` states; values from rows the statement does not lock (the fleet's status) are as of the statement's start, as they are in `issue.sql` today. It also ends the two-clock split: the task's deadline checks (`dc/guard.rs:66,67,77`, `dc/pins.rs:39,121,122`, `dc/transfer/mod.rs:272`, `dt/execution.rs:72`) compare against the instant the guard returns, which is what SQL-DEADLINE asks for
Test: new `one_guard_statement_opens_a_command` in `integration_turn_checkpoints/authority.rs`: `Window` over PinRelease, assert `ran.calls_containing("clock_timestamp()") == 0` for lone reads (`ran.calls_containing("SELECT clock_timestamp()") == 0`) and `ran.total() == 4`; the lock-order test stays `integration_turn_checkpoints/custody.rs`
Sign-off: ☐ yes ☐ no

### KS4. A checkpoint's retry key lives on its checkpoint row
Path and frequency: every turn Begin and every task Plan; every sweep of a settled turn
BEFORE  (`tc/plan.rs:86-114`, `tc/allocation.rs:94`, `dc/plan.rs:49`, `dc/sql/plan_insert.sql:21-22`, `tc/maintenance.rs:173-189`)
```
  #  statement file                       touches                          lock         RT
     turn Begin
  1  tc/sql/operation_replay.sql          thread.replay_receipts           –            1
  2  tc/sql/operation_insert.sql          thread.replay_receipts (INSERT)  –            1
     task Plan
  3  dc/sql/plan_replay.sql               thread.replay_receipts           –            1
  4  dc/sql/plan_insert.sql:21-22         thread.replay_receipts (INSERT)  –            (inside the plan insert)
     turn sweep, per settled turn
  5  tc/sql/maintenance_operations.sql    thread.replay_receipts (DELETE, 100 at a time)  1
  6  tc/sql/maintenance_head.sql:5        NOT EXISTS over thread.replay_receipts          (inside the head clear)
     task sweep
  –  nothing deletes a task's checkpoint keys
  Σ  turn Begin 2 RT · task Plan 1 RT · sweep 1 RT per settled turn · scope strings built at tc/mod.rs:52-54 and dc/mod.rs:58-60
```
The only deletes of `thread.replay_receipts` in `rustd/crates/**/src` are `tc/sql/maintenance_operations.sql:10` (turn scope) and `afd_fleet_lifecycle/src/replay/sql/expire.sql:1` (fleet create). A task's `<workspace>:durable_task:<task>:checkpoint` keys have no deleter and no foreign key, so one row per task Plan stays for good, past the task, the fleet and the workspace.
AFTER
```
  runner.checkpoints
    operation_id    UUID NOT NULL
    request_digest  TEXT NOT NULL
    uq (owner_id, operation_id)                       -- with KS2; (turn_id, …) and (durable_task_id, …) without it

  #  statement file     touches                 lock    RT
  1  guard.sql          LEFT JOIN the owner's checkpoint for this operation   (inside the guard, KS3)
  2  plan_insert.sql    writes operation_id and request_digest with the row   (inside the plan insert)
  Σ  0 extra statements · turn Begin −2 RT · task Plan −1 RT · sweep −1 RT per settled turn · 0 rows outside the cascade
```
ASCII flow:
```
before  Begin ─► read receipt ─► … ─► insert plan ─► insert receipt        sweep ─► delete receipts ─► clear head only when none left
after   Begin ─► guard (carries the replay) ─► … ─► insert plan            sweep ─► delete the owner row; its plans and their keys cascade
```
Bloat: a second table and a composed TEXT key for a fact that belongs to one row; a sweep rule that keeps a turn a candidate until its keys are paged out (`tc/maintenance.rs:143-146`); a leak on the task side; five statements and fragments
Saving: −2 RT per turn Begin, −1 RT per task Plan, −1 RT per settled turn in the sweep; `operation_replay.sql`, `operation_insert.sql`, `plan_replay.sql`, `maintenance_operations.sql` deleted. Cost: one more unique index on `runner.checkpoints` (8 with KS2, not 7)
FK check: the key cascades with its checkpoint, which cascades with its owner; `thread.replay_receipts` keeps no foreign key and keeps only fleet-create keys. Valid
UUIDv7: `operation_id` is the runner's version 7 `uuid` (`rec/turn/mod.rs:74`, `rec/capture.rs:55-57`); the composed `scope` TEXT is no longer written by checkpoints, which clears that row of the adherence table. Adheres
Why safe / risk: medium. A replay is answered while its plan row exists, where today it is answered for the owner's life (`schema/20261122090800_thread_replay_receipts.sql:6-7`). The difference shows only for a Begin retried after its plan was collected: today the lookup finds a key whose plan is gone and fails; afterwards the retry is a new Begin and passes or fails on `expected_head`. If the owner's-life guarantee must stay, the same columns go in a small `runner.checkpoint_operations (owner_id, operation_id)` table that cascades from the owner row; the savings are the same except one insert
Test: new `replayed_begin_reads_no_receipt_table` in `integration_turn_checkpoints/allocation.rs`: `Window` over a Begin and its replay, assert `ran.calls_containing("thread.replay_receipts") == 0`; `integration_durable_tasks/decisions/checkpoint_retention.rs` asserts no checkpoint key outlives its task
Sign-off: ☐ yes ☐ no

### KS5. Identifiers out of TEXT: typed object scope and typed assessment key
Path and frequency: every object registration, scope read and decision call; a rule fix, not a round-trip saving
BEFORE  (`tc/files.rs:56`, `tc/pages.rs:229`, `rec/turn/session.rs:45`, `dc/plan.rs:290,298`, `dt/decision/context.rs:78-92`)
```
  #  column                                   holds                                             read by
  1  runner.checkpoint_objects.repository     "turn:<turn uuid>" | "api:<fleet uuid>" | "github:<id>"   tc/sql/objects_scope.sql:13, uq_checkpoint_objects_live_content
  2  runner.checkpoints.repository            "api:<fleet uuid>" | "github:<id>"  (task rows only)      dc/sql/plan.sql:12, fk_checkpoints_base
  3  runner.decision_calls.assessment_key     "task/<task uuid>/<generation>/group/<group>/<sha256>"    LIKE '<subject>/%' at dt/decision/sql/block_profile_switch.sql:4
  Σ  3 TEXT columns carrying minted identifiers · 1 prefix match on a composed string
```
AFTER
```
  runner.checkpoint_objects
    scope_id    UUID          -- the turn's id, or the fleet's id for an API-only task
    repository  TEXT          -- the external repository id, GitHub targets only
    ck  num_nonnulls(scope_id, repository) = 1
    uq  (workspace_id, content_identity, scope_id, repository) NULLS NOT DISTINCT WHERE tombstoned_at IS NULL
  runner.checkpoints.repository        NULL unless the task targets a repository; an API-only task's scope is the row's fleet
  runner.decision_calls
    action_group_id    <its wire type>     assessment_digest TEXT
    uq (durable_task_id, durable_task_generation, action_group_id, assessment_digest, attempt_number)
    block_profile_switch.sql filters durable_task_id, durable_task_generation, action_group_id by equality
  Σ  0 TEXT columns carrying minted identifiers · 0 prefix matches · 0 round trips added or removed
```
ASCII flow:
```
before  runner ─► "turn:0198…" string ─► TEXT column ─► string equality
after   runner ─► typed scope (turn | fleet | repository) ─► uuid or external TEXT ─► typed equality
```
Bloat: three `format!` sites compose identifiers into strings the database then compares as text; the task id and generation are stored twice on `runner.decision_calls`, once typed and once inside the key
Saving: none in round trips; one rule violation per column removed; `block_profile_switch.sql` can use `idx_decision_calls_unresolved_fleet` with equality filters
FK check: `fk_checkpoints_base (checkpoint_base_id, workspace_id, repository)` is untouched: a base exists only for a repository target (`dc/base.rs:65-72`), where `repository` stays external TEXT. `scope_id` takes no foreign key: content outlives the turn that first uploaded it, as `owner_checkpoint_id` does. Valid
UUIDv7: `scope_id` is a `uuid` copy of a turn or fleet id. unverified: the type of `action_group_id`; `wire/durable_task` `DecisionAssessment::Goal` settles whether it is a `Uuid7` or an external string. Adheres after the change
Why safe / risk: medium. The scope is bound into every chunk's seal (`schema/20261122090500_runner_checkpoint_objects.sql:9`), so the runner must derive that binding from the typed scope in one place; a sealed object from before the change would not open, and nothing is in production. `NULLS NOT DISTINCT` keeps one live row per content and scope
Test: `afd_db/tests/integration_migrate` asserts no K column of type TEXT matches a `uuid` pattern after a save (a fixture save, then `SELECT … WHERE repository ~ '[0-9a-f]{8}-'` returns no row); `integration_turn_checkpoints/objects.rs` proves equal content in two turns registers two objects
Sign-off: ☐ yes ☐ no

### KS6. Constraints and indexes: what should exist, what should go
Path and frequency: every checkpoint insert, every purge, every workspace delete
BEFORE  (`schema/20261122090200_runner_checkpoints.sql`, `20261122090100_runner_checkpoint_bases.sql`, `20261122090400_runner_checkpoint_purges.sql`, `20261108123100_runner_runners.sql`)
```
  #  object                                        state today                                          cost
  1  runner.checkpoints.fleet_id key               redundant with the owner cascades                    1 key check + 1 entry in idx_checkpoints_fleet_id per insert
  2  fk_checkpoints_parent                         proves same workspace only                            a cross-owner chain would fail an owner's cascade
  3  runner.checkpoint_bases.workspace_id key      only a partial index leads with workspace_id          table scan per workspace delete
  4  runner.checkpoint_purges.completed_at         set by dc/sql/purge_complete.sql; row never deleted   unbounded growth, 1 dead row per object ever purged
  5  owner_run_id on checkpoints, pins, objects    no key, and no comment saying why                     SQL-FKNAME
  6  runner.runners.durable_tasks_enabled          DEFAULT true, never relied on by the insert           the one DEFAULT in area K
  7  uq_checkpoint_bases_id_workspace_id           (id, workspace_id)                                    duplicates the leading column of uq_checkpoint_bases_scope
  Σ  11 indexes on runner.checkpoints · 1 unindexed cascade · 1 table that only grows
```
AFTER
```
  1  drop the fleet_id key and idx_checkpoints_fleet_id (done by KS2; standalone otherwise)             −1 index entry, −1 key check per insert
  2  (parent_checkpoint_id, owner_id) → (id, owner_id)   (KS2), or two keys on the existing targets
     (id, turn_id) and (id, durable_task_id) without it                                                 same-owner chains proven
  3  uq_checkpoint_bases_id_workspace_id becomes (workspace_id, id), as runner.checkpoints has it
     (`20261122090200_runner_checkpoints.sql:59-60`)                                                    cascade indexed, 0 new indexes
  4  purge_complete.sql becomes DELETE; completed_at dropped; idx_checkpoint_purges_due no longer partial   table holds only owed deletes
  5  one sentence in each slot comment: runs are deletable history, so the column is compared, never joined
  6  drop the DEFAULT; the insert binds the column (`rn/sql/runner/insert_runner_with_history.sql:9`)
  Σ  10 indexes on runner.checkpoints standalone (7 with KS2) · 0 unindexed cascades · purges bounded by the backlog
```
ASCII flow:
```
before  object deleted ─► purge row ─► claimed ─► bucket delete ─► completed_at set ─► row stays
after   object deleted ─► purge row ─► claimed ─► bucket delete ─► row deleted
```
Bloat: a key and an index that guard nothing the owner cascade does not; a completed-purge row with no reader in `rustd/crates/**/src` (only `purge_claim.sql` and `purge_complete.sql` name the table); a cascade that scans
Saving: −1 index entry and −1 key check per checkpoint insert; `runner.checkpoint_purges` stops growing; no round-trip change
FK check: this proposal is the foreign-key repair list of section 3; after it every key is valid, indexed and no wider than its guarantee
UUIDv7: no identifier column changes type or source. Adheres
Why safe / risk: low. Item 4 changes three test assertions that read `completed_at IS NOT NULL` (`afd_fleet/tests/integration_durable_tasks/decisions/checkpoint_retention.rs:112`, `checkpoint_refusals/purge.rs:127`, `checkpoint_remote/incremental/cleanup.rs:30`) to "no row"; an object id is never reused, so a deleted purge cannot be owed again. Item 3 relies on a foreign key matching a unique constraint in any column order, which `fk_checkpoint_object_refs_checkpoint` already does against `uq_checkpoints_workspace_id_id`
Test: `afd_db/tests/integration_migrate` for the index and constraint list; `integration_durable_tasks/decisions/checkpoint_refusals/purge.rs` asserts the purge row is gone after acknowledgement
Sign-off: ☐ yes ☐ no

## 5b. Statement trims

These stand on today's schema unless they say otherwise. Under KS2 each lands once and serves both owners.

### K1. Assignment skips the resume probe for a turn that has no checkpoint
Path and frequency: every non-task run assignment, so every chat message's first run and every redelivery (`run/deliver/issue.rs:94-103`)
BEFORE  (`tc/head.rs:26-33`, through `tc/guard.rs:53-107` and `tc/allocation.rs:21-29`)
```
  #  statement file                     touches                             lock                RT
  0  BEGIN                                                                                      1
  1  dt/sql/run_scope.sql               thread.runs                         –                   1
  2  dt/sql/lock_scope.sql              identity.workspaces, fleet.fleets   KEY SHARE ×2        1
  3  rn/capacity/sql/share_host.sql     runner.runners                      FOR SHARE           1
  4  dt/sql/lock_thread.sql             thread.threads                      FOR NO KEY UPDATE   1
  5  tc/sql/lock_run.sql                thread.runs                         FOR UPDATE          1
  6  tc/sql/lock_turn.sql               thread.turns                        FOR UPDATE          1
  7  tc/sql/fresh_clock.sql             –                                   –                   1
  8  tc/sql/head.sql                    thread.turns, no row returned       –                   1
  9  tc/sql/fresh_clock.sql             –                                   –                   1
 10  tc/sql/fresh_clock.sql             –                                   –                   1
 11  COMMIT                                                                                     1
  Σ  10 statements · 12 round trips · 6 row locks · 0 rows changed
```
AFTER
```
  0 statements, when the assignment statement reports that the turn has no head and resumes no other turn.
  run/sql/run/assign_turn_head.sql:88-93 already returns the stamped turn; it returns two more booleans:
    a.head_checkpoint_id IS NOT NULL      (an EXISTS on the owner row under KS1)
    a.resumes_turn_id IS NOT NULL
  Otherwise the probe runs as today: 15 round trips with a head (6 after KS3).
  Σ  0 statements · 0 round trips · 0 locks
```
ASCII flow:
```
before  assign (1 statement, turn row locked, head column read at :76) ─► second transaction: 12 RT ─► "no head"
after   assign (1 statement, returns has_head, resumes) ─► no head and no resumed turn: nothing
```
Bloat: a second transaction re-locks six rows to read a column the assignment statement had under lock one round trip earlier; three lone clock reads; it runs even when resume is switched off (`run/deliver/issue.rs:94` is not gated on `checkpoint_resume_enabled()`)
Saving: −12 round trips and −6 row locks per assignment of a turn with no checkpoint
FK check: none touched
UUIDv7: reads `thread.turns.head_checkpoint_id` (`uuid`), adheres
Why safe / risk: low. Only a run that holds the turn can save. The assignment locked the turn row (`assign_turn_head.sql:71-77`, `FOR UPDATE … SKIP LOCKED`) and every checkpoint guard takes that row first (`tc/sql/lock_turn.sql`), so the head it read is committed and cannot move before this run's own first save. An answer's checkpoint sits on the turn it resumes; the walk in `tc/sql/lock_run.sql:20-28` only steps through `resumes_turn_id`, so keeping the probe whenever that column is set covers every such run. unverified: that every path into `render_assignment` stamps through `assign_turn_head.sql`; the two binders at `run/assign/ledger.rs:128,174` settle it
Test: extend `rustd/crates/daemon/afd_fleet/tests/integration_assignment_delivery.rs` (it already opens a `Window` at `:45`): deliver a first assignment through the renderer and assert `ran.calls_containing("next_checkpoint_generation") == 0` and `transactions_begun` rose by the assignment's own count
Sign-off: ☐ yes ☐ no

### K2. An API-only turn save is one command
Path and frequency: every recovery boundary of a turn that has no workspace files (`rustd/crates/runner/afr_agent/src/loop/recovery_boundary.rs:144`; runner sends Begin at `rec/turn/capture.rs:54`, Commit at `:94-147`). unverified: how many boundaries a typical turn crosses; the callers of `save_boundary` settle it
BEFORE  (`tc/plan.rs:25-66` and `tc/commit.rs:28-61`)
```
  #   statement file                 touches                        lock                RT
      Begin
  0   BEGIN                                                                             1
  1-7 guard: run_scope, lock_scope, share_host, lock_thread, lock_run, lock_turn, fresh_clock      7
  8   tc/sql/head_insert.sql         thread.turns (UPDATE)          row                 1
  9   tc/sql/head.sql                thread.turns                   FOR NO KEY UPDATE   1
 10   tc/sql/fresh_clock.sql                                                            1
 11   tc/sql/operation_replay.sql    thread.replay_receipts         –                   1
 12   tc/sql/abandon_stale.sql       runner.checkpoints             FOR UPDATE          1
 13   tc/sql/pending.sql             runner.checkpoints             FOR UPDATE          1
 14   tc/sql/ready_count.sql         runner.checkpoints             –                   1
 15   tc/sql/fresh_clock.sql                                                            1
 16   tc/sql/head_allocate.sql       thread.turns (UPDATE)          row                 1
 17   tc/sql/fresh_clock.sql                                                            1
 18   tc/sql/plan_insert.sql         runner.checkpoints (INSERT)    –                   1
 19   tc/sql/operation_insert.sql    thread.replay_receipts (INSERT)                    1
 20   dc/sql/pages_allocate.sql      runner.checkpoint_pages, empty list                1
 21   tc/sql/plan.sql                runner.checkpoints             FOR UPDATE          1
 22   tc/sql/fresh_clock.sql                                                            1
 23   tc/sql/pin_insert.sql          runner.checkpoint_pins (INSERT)                    1
 24   tc/sql/fresh_clock.sql                                                            1
 25   COMMIT                                                                            1
      Commit
 26   BEGIN                                                                             1
 27-33 guard, as 1-7                                                                    7
 34   tc/sql/head.sql                thread.turns                   FOR NO KEY UPDATE   1
 35   tc/sql/fresh_clock.sql                                                            1
 36   tc/sql/plan.sql                runner.checkpoints             FOR UPDATE          1
 37   tc/sql/pin.sql                 runner.checkpoint_pins         FOR UPDATE          1
 38   tc/sql/fresh_clock.sql                                                            1
 39   vault envelope read            vault secret row (`afd_vault/src/load.rs:67`)      1
 40   tc/sql/fresh_clock.sql                                                            1
 41   tc/sql/commit.sql              runner.checkpoints (UPDATE)    row                 1
 42   tc/sql/head_swap.sql           thread.turns (UPDATE)          row                 1
 43   tc/sql/pin_release.sql         runner.checkpoint_pins (UPDATE)                    1
 44   tc/sql/fresh_clock.sql                                                            1
 45   tc/sql/plan.sql                runner.checkpoints, second load                    1
 46   latest_save_notice.sql         thread.turns, JSON walk        –                   1
 47   tc/sql/fresh_clock.sql                                                            1
 48   COMMIT                                                                            1
  Σ   45 statements · 49 round trips · 2 transactions · 12 lone clock reads · 3 updates of the turn row
      (a third and later save adds one retire_ready.sql: 50)
```
AFTER  (a `Save` action carrying the Begin fields and the root; on KS3's guard)
```
  #  statement file            touches                                   lock               RT
  0  BEGIN                                                                                  1
  1  guard.sql                 parents, thread, run, turn, head, clock   as KS3             1
  2  operation receipt insert  thread.replay_receipts; a conflict is the replay   –         1   (0 with KS4)
  3  abandon_stale.sql         runner.checkpoints; reports this run's live pending plan     1
  4  retire_ready.sql          runner.checkpoints; counts and retires in one                1
  5  head_allocate.sql         head state; first generation by COALESCE; head set here      1
  6  vault envelope read       vault secret row                                             1
  7  plan_insert.sql           runner.checkpoints, born ready with its sealed root          1
  8  COMMIT                                                                                 1
  Σ  7 statements · 9 round trips · 1 transaction · 0 lone clock reads · 0 pins   (8 round trips with KS4; +1 when folds are named)
     on today's guard, without KS3: 25 round trips
```
ASCII flow:
```
before  runner ─ Begin ─► 26 RT ─► plan + writer pin ─► runner ─ Commit ─► 23 RT ─► ready, head moved, pin released
after   runner ─ Save ──► 9 RT ──► ready, head moved
```
Bloat: a plan row and a writer pin exist only to hold custody between two commands that upload nothing; the guard runs twice; the plan is loaded three times and written twice; the head row is updated three times; an empty page allocation; a notice lookup that an API-only save cannot have opened (only an object registration records a refusal, `tc/objects.rs:53-66`)
Saving: −40 round trips per API-only save (49 to 9); −24 on today's guard (49 to 25)
FK check: the row satisfies the same keys as today; no pin row is written, so `runner.checkpoint_pins.checkpoint_id` is not exercised
UUIDv7: the checkpoint id is minted as today (`tc/allocation.rs:88`); the pin id is not minted. Adheres
Why safe / risk: medium. A row born ready meets `ck_checkpoints_ready_root` and `ck_checkpoints_turn_ready`; the head still moves by compare-and-swap against `expected_head`; one generation number per turn is still `uq_checkpoints_turn_id_generation`. The wire gains an action; the runner protocol has one version edited in place (`.orly/LOCAL.md`). A save with files keeps Begin and Commit
Test: new `api_only_save_is_one_transaction` in `afd_fleet/tests/integration_turn_checkpoints/commits.rs`: `transactions_begun` rises by 1, `ran.total() == 7`, `ran.calls_containing("SELECT clock_timestamp()") == 0`
Sign-off: ☐ yes ☐ no

### K3. Files path: statements that re-read or do nothing
Path and frequency: every turn save with files (Begin, Commit) and every restore (Read, Adopt, PinRelease)
BEFORE  (callers named per row)
```
  #  statement file                    why it is redundant                                          caller                    RT
  1  tc/sql/pending.sql                abandon_stale.sql locked the same rows one statement earlier;
                                       uq_checkpoints_turn_id_pending refuses a second pending plan  tc/allocation.rs:39        1
  2  tc/sql/ready_count.sql            its count is retire_ready.sql's own candidate test            tc/allocation.rs:47        1
  3  tc/sql/plan.sql after the insert  re-reads the row this transaction just wrote                  tc/plan.rs:59              1
  4  tc/sql/plan.sql, second load      re-reads the row commit.sql just updated                      tc/commit.rs:48            1
  5  tc/sql/root.sql                   re-reads the row plan.sql locked, for two more columns        tc/root.rs:139-174         1
  6  tc/sql/adopt_folds.sql            runs with an empty id list                                    tc/folds.rs:63-80          1
  7  PinRelease after Adopt            a whole command to release the pin Adopt just proved          rec/turn/mod.rs:91-134    15
  8  dc/sql/pages_allocate.sql         runs with an empty list on an API-only Begin                  tc/allocation.rs:105       1
  Σ  Begin 26 · Commit 23 · Read 20 · Adopt 17 + PinRelease 15
```
AFTER
```
  1  abandon_stale.sql also returns the plans it left live                                           0
  2  retire_ready.sql tests the count in its candidate step                                          0
  3  plan_insert.sql RETURNING the plan                                                              0
  4  commit.sql RETURNING the sealed columns                                                         0
  5  Read loads the plan with its root in one statement                                              0
  6  skipped when the plan covers no fold                                                            0
  7  Adopt releases its reader pin in the same transaction                                           +1 statement in Adopt, −1 command
  8  skipped when the plan has no page                                                               0
  Σ  Begin 23 with files (22 API-only, where row 8 also goes) · Commit 22 · Read 19 · Adopt 18 with the release
     (17 without folds) · PinRelease only on a failed restore
```
ASCII flow:
```
before  restore: Read ─► pages ─► Adopt (17 RT) ─► PinRelease (15 RT)
after   restore: Read ─► pages ─► Adopt, pin released inside
```
Bloat: four re-reads of rows the transaction holds, two statements with nothing to do, one command that exists to run one UPDATE
Saving: −3 round trips per Begin with files, −1 per Commit, −1 per Read, −14 per restore (the PinRelease command goes, one statement joins Adopt), −1 more per Adopt without folds
FK check: none touched
UUIDv7: none touched
Why safe / risk: low. Each removed read is of a row this transaction already holds `FOR UPDATE` or has just written, so no other transaction can have changed it. The runner sends PinRelease directly after Adopt (`rec/turn/mod.rs:91-134`); a failed restore still sends it alone (`rec/turn/restore.rs:86-90`)
Test: `integration_turn_checkpoints/lifecycle.rs`: a `Window` over a full restore asserts `transactions_begun` is one lower and `ran.calls_containing("FROM runner.checkpoints")` drops by the reads above; `folded.rs` covers Adopt with folds
Sign-off: ☐ yes ☐ no

### K4. A marker column replaces the save-notice walk on every Commit
Path and frequency: every Commit of either owner (`tc/commit.rs:56`, `dc/commit.rs:62`)
BEFORE  (`run/save_ceilings.rs:113-123` → `rustd/crates/daemon/afd_turns/src/view/activity.rs:219-239,165-182`)
```
  #  statement file                                       touches                                   lock   RT
  1  afd_turns/src/view/sql/latest_save_notice.sql        thread.turns: the fleet's activity turns,
                                                          newest first, four JSON predicates a row   –      1
  Σ  1 statement · 1 round trip · rows read: every activity turn of the fleet when no notice matches
```
The statement filters `request_json ->> 'kind'`, `->> 'scope'` and `->> 'durable_task_id'` and stops at the first match (`latest_save_notice.sql`, 13 lines). A fleet that was never refused a save has no match, so the walk covers the whole `(thread_id, kind)` range of `idx_turns_thread_id_kind_created_at_id` (`schema/20261108125100_thread_turns.sql:90`) on every Commit.
AFTER
```
  thread.threads.save_refused_at          TIMESTAMPTZ(3)    -- turn scope: the notice is per fleet
  the task's owner row .save_refused_at   TIMESTAMPTZ(3)    -- task scope (fleet.durable_tasks without KS1)
  set in the transaction that records the refusal (`tc/objects.rs:53-66`, `dc/objects.rs:108`);
  returned by the guard, which already locks both rows; cleared by the Commit that writes the "fits again" notice
  Σ  0 statements on a Commit with no open refusal · 1 insert + 1 clear when one is open
```
ASCII flow:
```
before  Commit ─► walk the fleet's activity turns ─► usually nothing
after   Commit ─► guard row says "no refusal open" ─► nothing
```
Bloat: a per-save search of the hottest table for a fact that changes only when a save is refused
Saving: −1 round trip per Commit, and a read that grows with the fleet's history becomes a column the guard returns
FK check: none; the columns are timestamps on rows whose keys are unchanged
UUIDv7: no identifier involved
Why safe / risk: low to medium. The marker and the notice are written in one transaction under the thread row lock (`dt/sql/lock_thread.sql`) or the task row lock, which every refusal and every Commit already holds, so the two cannot disagree. unverified: that a refusal is recorded only on the two registration paths; the callers of the refusal recorder in `run/save_ceilings.rs` settle it
Test: `afd_fleet/tests/integration_turn_checkpoints/save_ceilings.rs`: a `Window` over a Commit with no open refusal asserts `ran.calls_containing("request_json ->> 'kind'") == 0`; with one open, the notice is written once and the marker is NULL afterwards
Sign-off: ☐ yes ☐ no

### K5. Pages travel in batches; Commit proves the manifest with two set statements
Path and frequency: every page of every save with files and of every restore (`rec/turn/capture.rs:168-200`, `rec/turn/reading.rs:109-156`, `rec/capture.rs:268-301`: one command per page)
BEFORE  (`tc/pages.rs:41-93`, `tc/manifest.rs:18-23`)
```
  #    statement file                    touches                               lock          RT
       per page, PageWrite
  0-12 BEGIN, guard (7), head.sql, fresh_clock, plan.sql, pin.sql, fresh_clock                13
  13   tc/sql/objects_scope.sql          runner.checkpoint_objects, refs, chain  –            1
  14   tc/sql/fresh_clock.sql                                                                 1
  15   tc/sql/refs_insert.sql            runner.checkpoint_object_refs (INSERT)               1
  16   tc/sql/page_write.sql             runner.checkpoint_pages (UPDATE)                     1
  17-19 fresh_clock, fresh_clock, COMMIT                                                      3
       per page again, inside Commit
  20   tc/sql/page_read.sql              runner.checkpoint_pages               FOR UPDATE     1
  21   tc/sql/objects_scope.sql          the same objects, second time                        1
  22   tc/sql/fresh_clock.sql                                                                 1
  Σ    23 round trips per page on save · 17 per page on restore (PageRead) · task: 14 per page
```
AFTER
```
  PageWrite and PageRead carry as many pages as the frame holds: a page is at most 1 MiB
  (`wire/durable_task/checkpoint/mod.rs:31`), a frame 32 MiB (`wire/protocol/mod.rs:29`).
  #  statement file         touches                                                     RT
     per batch, PageWrite (on KS3's guard: BEGIN, guard, plan, pin … COMMIT)
  1  objects_scope.sql      every object the batch names, once                          1
  2  refs_insert.sql        all edges, one unnest                                       1
  3  page_write.sql         all pages of the batch, one unnest                          1
     Commit
  4  one pages read for the plan · 5 one objects_scope.sql for all pages                2
  Σ  8 round trips per batch on KS3's guard (20 on today's) + 2 at Commit, whatever the page count inside a frame
```
ASCII flow:
```
before  10 pages ─► 10 commands × 20 RT + Commit re-checks 10 × 3 RT = 230
after   10 pages ─► 1 command × 8 RT   + Commit re-checks 2 RT       = 10      (22 on today's guard)
```
Bloat: the guard, the plan and the pin are re-proved once per page; Commit reads every page and its objects again, one page at a time, the classic one-query-per-row loop
Saving: for P pages in one frame, 23P becomes 10 on save and 17P becomes 6 on restore; on today's guard 23P becomes 22 and 17P becomes 17
FK check: `runner.checkpoint_pages.checkpoint_id` and the three ref keys are written exactly as before, in sets. Valid
UUIDv7: page ids are the ones the plan allocated (`tc/allocation.rs:89`, `dc/plan.rs:193`). Adheres
Why safe / risk: medium. Each page's digest and position are still checked row by row in the daemon; only the transport and the reads become sets. The frame is the one bound, so no page-count cap is invented. unverified: that the turn owner's pages use the same 1 MiB size the task's do (`rec/capture.rs:117`)
Test: `afd_fleet/tests/integration_turn_checkpoints/page_writes.rs`: a `Window` over writing three pages asserts `transactions_begun` rose by 1 and `ran.calls_containing("UPDATE runner.checkpoint_pages") == 1`; `manifest.rs` asserts a three-page Commit runs the scope read once
Sign-off: ☐ yes ☐ no

### K6. Objects and Uploads return what they wrote instead of reading it back
Path and frequency: every object registration batch and every upload batch, both owners
BEFORE  (`tc/objects.rs:107,118`; `tc/transfer.rs:88,60`; `dc/objects.rs:177,83`; `dc/transfer/mod.rs:67,103`)
```
  #  statement file                         touches                     lock   RT
     Objects
  1  dc/sql/objects_content.sql             runner.checkpoint_objects   –      1    before the insert
  2  dc/sql/objects_insert.sql              runner.checkpoint_objects (INSERT) 1
  3  dc/sql/objects_content.sql             the same rows plus the new  –      1    after the insert
     Uploads
  4  objects_scope.sql                      runner.checkpoint_objects   –      1    before the descriptors
  5  dc/sql/descriptors.sql                 runner.checkpoint_objects (UPDATE) 1
  6  objects_scope.sql                      the same rows again         –      1    after the descriptors
  Σ  turn Objects 26 · turn Uploads 21 · task Objects 19 · task Uploads 14
```
AFTER
```
  2  objects_insert.sql … RETURNING the inserted rows, merged with read 1 in the daemon      −1
  5  descriptors.sql … RETURNING the frozen rows                                             −1
  Σ  turn Objects 25 · turn Uploads 20 · task Objects 18 · task Uploads 13
```
ASCII flow:
```
before  read ─► write ─► read the same rows
after   read ─► write RETURNING
```
Bloat: one duplicate read per batch on four paths
Saving: −1 round trip per Objects batch and −1 per Uploads batch, both owners
FK check: none touched
UUIDv7: object ids are minted at `dt/storage/registration.rs:46`. Adheres
Why safe / risk: low. Registrations in one workspace run one at a time under `identity.lock_workspace_storage` (`schema/20261108120300_identity_workspaces.sql:45-49`), so the rows after the insert are the rows before it plus the rows it returns
Test: `afd_fleet/tests/integration_turn_checkpoints/objects.rs`: a `Window` over one registration asserts `ran.calls_containing("content_identity = ANY") == 1`
Sign-off: ☐ yes ☐ no

### K7. Task owner: stop re-reading rows the transaction holds
Path and frequency: every task checkpoint command; a task save is at least five (Plan, Objects, Uploads, PageWrite, Commit). Needed only if KS2 and KS3 are not taken; they include all of it
BEFORE  (`dc/plan.rs:31-118`, with `dt/guard.rs:77-120`, `dt/execution.rs:44-87`, `dc/pins.rs:15-72`)
```
  #  statement file                      touches                         lock                RT
     Plan, API-only target, first save
  0  BEGIN                                                                                   1
  1  dt/sql/run_scope.sql                thread.runs                     –                   1
  2  dt/sql/lock_scope.sql               identity.workspaces, fleet.fleets  KEY SHARE ×2     1
  3  dt/sql/lock_thread.sql              thread.threads                  FOR NO KEY UPDATE   1
  4  dt/sql/run.sql                      thread.runs                     FOR UPDATE          1
  5  dc/sql/plan_replay.sql              thread.replay_receipts          –                   1
  6  dt/sql/lock_durable_task.sql        fleet.durable_tasks             FOR UPDATE          1   one column kept (`dt/execution.rs:59`)
  7  dt/sql/read.sql                     fleet.durable_tasks again + checkpoints + effects   1
  8  dc/sql/durable_task_target.sql      fleet.durable_tasks, third read                     1   `read.sql:1` already returned `target`
  9  dc/sql/lock_storage.sql             identity.workspaces             FOR NO KEY UPDATE   1
 10  dc/sql/abandon_capture.sql          runner.checkpoints (UPDATE)                         1
 11  dc/sql/retire_unfinished_base.sql   runner.checkpoint_bases (UPDATE)                    1
 12  dc/sql/plan_insert.sql              durable_tasks, checkpoints, receipts                1
 13  dc/sql/pages_allocate.sql           runner.checkpoint_pages (INSERT)                    1
 14  dc/sql/plan.sql                     the row just inserted           FOR UPDATE          1
 15  dc/sql/pin_replace.sql              pins of a checkpoint created one statement ago      1
 16  dc/sql/live_pin.sql                 the same, still none            FOR UPDATE          1
 17  dc/sql/pin_insert.sql               runner.checkpoint_pins (INSERT)                     1
 18  dc/sql/pin.sql                      the pin just inserted           FOR UPDATE          1
 19  COMMIT                                                                                  1
  Σ  18 statements · 20 round trips (21 with a parent)
     Commit 22: plan.sql three times (`dc/commit.rs:40`, `dc/guard.rs:43`, `dc/commit.rs:147`), pin_live_now.sql after lock_storage.sql
     PinRenew 12: pin.sql before and after pin_renew.sql (`dc/pins.rs:94,136`)
```
AFTER
```
  6  lock_durable_task.sql returns the task columns a checkpoint command checks; read.sql not run     −1 on every command
  8  the target comes from row 6                                                                      −1
 14  plan_insert.sql RETURNING                                                                        −1
 15, 16  skipped for a plan created in this transaction                                               −2
 18  pin_insert.sql RETURNING                                                                         −1
     Commit: one plan load passed down, plan_ready.sql RETURNING, pin liveness read inside the storage lock statement   −4 with row 6
     PinRenew: pin_renew.sql RETURNING                                                                −2 with row 6
  Σ  Plan 14 · Commit 18 (17 with K4) · PinRenew 10 · Objects 18 · Uploads 13 · PageWrite 13
     with KS3's guard as well: Plan 7 · Commit 13 · PinRenew 6
```
ASCII flow:
```
before  lock task ─► read task ─► read task.target ─► insert plan ─► read plan ─► look for pins ─► insert pin ─► read pin
after   lock task (returns what is checked) ─► insert plan RETURNING ─► insert pin RETURNING
```
Bloat: the task row is read three times in one Plan, the plan three times in one Commit, the pin twice in a Plan and three times in a PinRenew; two statements search for pins on a checkpoint that did not exist a statement earlier
Saving: −6 round trips per Plan, −4 per Commit, −2 per PinRenew, −1 on every other task command; a one-page task save goes from 89 to 76, and to 50 with KS3, K4, K5 and K6
FK check: none touched
UUIDv7: none touched
Why safe / risk: medium. Every value a checkpoint command checks is a column of the task row it has locked: generation, stop generation, state, deadline, usage and limits, cursors, pointer, target (`dt/execution.rs:68-80`, `dc/commit.rs:152-160`, `dc/plan.rs:132,280`). `read.sql` adds the pointer's generation and the latest effect (`dt/sql/read.sql:17-25`), which no checkpoint command reads. unverified: that nothing downstream of `Owned.snapshot` on these paths reads those two joined values; the uses of `owned.snapshot` under `dc/` settle it
Test: `afd_fleet/tests/integration_durable_tasks/decisions/checkpoint.rs`: a `Window` over a Plan asserts `ran.total() == 12` and `ran.calls_containing("FROM fleet.durable_tasks") == 1`
Sign-off: ☐ yes ☐ no

### K8. The reader-pin cap refuses the 65th restore for good; unnamed numbers
Path and frequency: every turn Read (a restore); the refusal after 64 restores of one generation
BEFORE  (`tc/pins.rs:133-168`)
```
  #  statement file                 touches                   lock          RT
  1  tc/sql/reader_pin.sql          runner.checkpoint_pins    FOR UPDATE    1
  2  tc/sql/fresh_clock.sql                                                 1
  3  tc/sql/reader_capacity.sql     runner.checkpoint_pins    –             1    count(*) of every reader pin, released ones too
     if count >= 64 → refuse (`tc/pins.rs:161`)
  4  tc/sql/fresh_clock.sql                                                 1
  5  tc/sql/pin_insert.sql          runner.checkpoint_pins (INSERT)         1
  Σ  5 round trips · a cap of 64 with no name and no forcing limit
```
`reader_capacity.sql` has no `released_at IS NULL`, and a pin row is deleted only with its checkpoint. A head that is restored 64 times without a new save (a turn redelivered that often) refuses every later Read.
AFTER
```
  1  reader_pin.sql                 runner.checkpoint_pins    FOR UPDATE    1
  5  pin_insert.sql                 runner.checkpoint_pins (INSERT)         1
  Σ  2 round trips with KS3 (4 on today's clock reads) · no cap: uq_checkpoint_pins_live already allows one live reader per run
```
ASCII flow:
```
before  Read ─► count all reader pins ever ─► 64? refuse
after   Read ─► insert; the live-pin unique index is the bound
```
Bloat: a count that grows with history, guarding a limit the unique index already enforces for live pins
Saving: −1 round trip per Read (−2 with its clock read); one permanent refusal removed
FK check: none touched
UUIDv7: the pin id is minted at `tc/pins.rs:164`. Adheres
Why safe / risk: low. `uq_checkpoint_pins_live (checkpoint_id, owner_run_id, kind) WHERE released_at IS NULL` (`schema/20261122090700_runner_checkpoint_pins.sql:28-29`) bounds live readers; only one run holds a turn at a time. Other numbers in area K with no name or no forcing limit beside them, for the owner to name or remove under "No invented limits": `PLANS_PER_OWNER = 64` and `BATCH = 100` (`tc/maintenance.rs:8-9`); `101` for a page of 100 (`dc/transfer/mod.rs:207-211`); `.min(4)` and `buffer_unordered(4)` (`dc/maintenance/purge.rs:24,44`); `64 * 1024 * 1024` history bytes (`dc/manifest.rs:187`); `16_385` (`tc/folds.rs:33`) beside `16_384` (`tc/root.rs:47`); `256` written out (`rec/session.rs:60`) beside `CHECKPOINT_BATCH` (`wire/durable_task/checkpoint/mod.rs:33`); `"writer"` written out (`dc/plan.rs:63`); two retention counts (KS2)
Test: `afd_fleet/tests/integration_turn_checkpoints/lifecycle.rs`: 65 rounds of Read and PinRelease on one head all succeed; a `Window` over one Read asserts `ran.calls_containing("count(*)::bigint FROM runner.checkpoint_pins") == 0`
Sign-off: ☐ yes ☐ no

### K9. Sweeps: acknowledge purges in batches, retire a turn's generations in one delete
Path and frequency: every 5 minutes per daemon (`dc/maintenance/mod.rs:20`, driven from `rustd/crates/daemon/main/src/checkpoint_maintenance.rs:38`); per purged object and per due turn
BEFORE  (`dc/maintenance/purge.rs:19-90`, `tc/maintenance.rs:66-191`)
```
  #  statement file                       touches                       lock                RT
     purge, per 4 objects
  1  BEGIN · dc/sql/purge_claim.sql · COMMIT                             SKIP LOCKED         3
     then per object
  2  BEGIN                                                                                   1
  3  dc/sql/lock_workspace.sql            identity.workspaces           KEY SHARE           1
  4  dc/sql/lock_storage.sql              the same row                  FOR NO KEY UPDATE   1
  5  dc/sql/purge_complete.sql            runner.checkpoint_purges (UPDATE)                 1
  6  COMMIT                                                                                  1
     turn retention, per due turn with P generations
  7  BEGIN · lock_scope · maintenance_lock_head · maintenance_lock_plans · maintenance_lock_pins · fresh_clock   6
  8  per generation: SAVEPOINT · maintenance_delete.sql · RELEASE                           3P
  9  maintenance_operations.sql · maintenance_head.sql · COMMIT                             3
  Σ  purge: 23 round trips and 5 transactions per 4 objects · turn retention: 9 + 3P (15 for two generations)
```
AFTER
```
  1  BEGIN · purge_claim.sql · COMMIT                                                       3
  2  per workspace in the claimed batch: BEGIN · lock_storage.sql · purge_complete.sql over an id array · COMMIT   4
  7  BEGIN · lock_scope · lock the owner row · one set delete in the form of dc/sql/retention_delete.sql,
     which keeps every ancestor a surviving delta names · head clear · COMMIT              6
  Σ  purge: 7 round trips and 2 transactions per 4 objects of one workspace · turn retention: 6, whatever P
     (7 without KS4, which is what removes maintenance_operations.sql)
```
ASCII flow:
```
before  claim 4 ─► 4 × (begin, lock, lock, complete, commit)        retire: savepoint, delete, catch the key error, per generation
after   claim 4 ─► 1 × (begin, lock, complete all, commit)          retire: one delete that never names a needed ancestor
```
Bloat: one transaction per acknowledged object; two locks on one workspace row where the stronger covers the weaker; a foreign-key violation used as control flow (`tc/maintenance.rs:130`); a second retention design beside the task's set delete
Saving: −16 round trips per 4 purged objects; −(3 + 3P) per due turn (−9 for two generations)
FK check: `fk_checkpoints_parent` is no longer tripped on purpose; the delete leaves it satisfied by construction. Valid
UUIDv7: none touched
Why safe / risk: low to medium. The task owner's `retention_delete.sql:17-26` already computes the kept ancestors with a recursive set and has its own tests; the turn owner adopts the same form. unverified: what `lock_storage` returns for a workspace that no longer exists, which the single lock must report as the first lock does today (`dc/maintenance/mod.rs:113-124`)
Test: `afd_fleet/tests/integration_durable_tasks/decisions/checkpoint_refusals/purge.rs`: a pass that purges four objects raises `transactions_begun` by 2; `integration_turn_checkpoints/retirement.rs`: a `Window` over a due turn asserts `ran.calls_containing("DELETE FROM runner.checkpoints") == 1`
Sign-off: ☐ yes ☐ no

### K10. The host row lock: weaker in the guard, non-key in assignment
Path and frequency: every turn checkpoint command against every heartbeat (10 s per host, `rn/timing/mod.rs:43`), every assignment and every renewal on the same host
BEFORE  (`tc/guard.rs:63-66`; `rn/capacity/mod.rs:174-192,246-252`)
```
  #  statement file                                       touches          lock                held
  1  rn/capacity/sql/share_host.sql  (turn guard)         runner.runners   FOR SHARE           to the command's COMMIT
  2  rn/capacity/sql/lock_host.sql   (assign, renew)      runner.runners   FOR UPDATE          to the assignment's COMMIT
  3  rn/sql/runner/heartbeat_with_transition_history.sql  runner.runners   FOR NO KEY UPDATE   one statement
  Σ  1 conflicts with 2 and with 3; 2 conflicts with everything, including the KEY SHARE that an insert
     into thread.runs or runner.history takes on the runner it names
     the task guard takes no host lock at all (`dt/guard.rs:77-120`)
```
AFTER
```
  1  share_host.sql      FOR KEY SHARE         conflicts only with the runner's deletion
  2  lock_host.sql       FOR NO KEY UPDATE     its one write is run_version + 1, a non-key column
                                               (`run/sql/run/insert_run_with_turn.sql:74-75`)
  3  unchanged
  Σ  1 conflicts with neither 2 nor 3; two assignments on one host still exclude each other; 0 round trips changed
```
ASCII flow:
```
before  page write (20 RT, host shared) ──blocks──► heartbeat, assignment, renewal on that host ──queue──► later checkpoint commands
after   page write (host key-shared)                heartbeat, assignment, renewal proceed
```
Bloat: every checkpoint command of every run on a host holds off that host's liveness write and its placements for the length of the command; a waiting exclusive locker then queues later sharers behind it
Saving: no round trips; removes a lock wait per conflicting pair. The census stays a separate statement after the host lock by design (`rn/capacity/mod.rs:166-170`: its snapshot must follow the lock), so it is not merged
FK check: `thread.runs.runner_id`, `thread.threads.last_runner_id` and `runner.history.runner_id` take KEY SHARE on the runner at insert; with `lock_host` at NO KEY UPDATE they no longer wait on an assignment. Valid
UUIDv7: none touched
Why safe / risk: medium, and the owner's call: `rn/capacity/mod.rs:182-183` states the intent that "exclusive placement and runner-row changes wait until this transaction ends". What is given up: a cordon or status change can commit while a checkpoint command is open. `can_continue()` (`tc/guard.rs:65`) was judged at the guard, which is all the task guard and `dt/decision/sql/issue.sql:95` do today, and a runner that holds an active run cannot be deleted (`rn/sql/runner_admin/delete_runner_if_in_state.sql:6`). NO KEY UPDATE conflicts with itself, so the census is still read by one assignment at a time. The turn guard calls `share_host` with the runner id alone (`tc/guard.rs:63`), so it proves no connection or credential there
Test: `rustd/crates/daemon/afd_runner/tests/integration_capacity/concurrent.rs`: hold a turn guard open, then run a heartbeat and an assignment under a short `lock_timeout`; neither times out
Sign-off: ☐ yes ☐ no

### K11. Heartbeat: two statements a beat when nothing is parked
Path and frequency: every 10 seconds per runner host (`rn/timing/mod.rs:43`), 8,640 beats a day per host
BEFORE  (`rn/heartbeat/mod.rs:97-236`)
```
  #  statement file                                        touches                    lock                RT
  1  rn/sql/runner/select_runner_assigned_policy.sql       runner.runners             –                   1   `rn/heartbeat/policy.rs:75`
  2  rn/sql/runner/heartbeat_with_transition_history.sql   runner.runners (UPDATE)    FOR NO KEY UPDATE   1   `rn/heartbeat/cordon.rs:26-88`
  3  rn/sql/parked/clear_dropped_parks.sql                 thread.threads (UPDATE)    rows cleared        1   `rn/heartbeat/parked.rs:55-60`, runs on every beat
  4  rn/sql/parked/select_parks_to_release.sql             thread.threads, fleets     –                   1   only when the runner lists parks
  Σ  3 statements · 3 round trips · autocommit · 1 row lock · verdict and self-test writes only on change (`rn/heartbeat/verdict.rs:24-56`)
```
AFTER
```
  1  unchanged                                                                                             1
  2  the liveness statement also returns EXISTS (a parked thread of this host), served by
     idx_threads_last_runner_id_parked (`schema/20261108123650_thread_threads.sql:22-23`)                 1
  3  skipped when that is false and the runner lists no park                                               0
  Σ  2 statements · 2 round trips on a host with no parked thread
```
ASCII flow:
```
before  beat ─► policy ─► liveness ─► clear parks (0 rows)
after   beat ─► policy ─► liveness (reports "no parks") 
```
Bloat: an UPDATE that matches no row on every beat of every host without a parked thread; two event identifiers drawn per beat (`rn/heartbeat/cordon.rs:33`) and used only on a transition
Saving: −1 round trip per beat per host with no parked thread. The policy read stays first: the verdict it feeds is computed before the liveness write (`rn/heartbeat/mod.rs:176-197`)
FK check: none touched; `runner.history.runner_id` is written only on a transition
UUIDv7: event ids from `rn/heartbeat/mod.rs:239-240`. Adheres
Why safe / risk: low. A park written after the liveness statement is cleared on the next beat, the window `clear_dropped_parks.sql:5` already leaves with its `updated_at` test. Also found: `rn/capacity/sql/record_choice.sql` has no production caller; `choice::record` is called only from `afd_runner/tests/integration_capacity/choice.rs:72,104`, and production advances `run_version` inside `run/sql/run/insert_run_with_turn.sql:74-75`. Delete the statement and the function, or the test proves code nothing runs
Test: `rustd/crates/daemon/afd_runner/tests/integration_runner_plane/report_writes.rs` (it already opens a `Window` at `:55`): a steady beat asserts `ran.total() == 2`; a beat on a host with a parked thread asserts 3
Sign-off: ☐ yes ☐ no

## 6. The prior scan's C1–C17: verified, corrected or rejected

Each item of `docs/reviews/m265-schema/scan_report.md:333-454` was re-derived from the callers named in the proposals above; none is copied.

| item | verdict | lands as | what changed on verification |
|---|---|---|---|
| C1 skip resume with no head | verified: 12 RT, 10 statements | K1 | The probe is not gated on `checkpoint_resume_enabled()` either (`run/deliver/issue.rs:94`). The invariant is the turn row lock the assignment holds, plus keeping the probe when `resumes_turn_id` is set |
| C2 fold the clock reads | verified: 12 per API-only save | KS3 | Taken whole by the one guard statement, not statement by statement |
| C2b drop the re-checks | not taken | – | A statement that waits on a lock still returns its own clock value, so a run past its deadline is still refused |
| C3a, C3b shorter guard | verified | KS3, KS1 | Both are steps of the one guard statement; the head is no longer on the turn row |
| C3c thread and run in one statement | objection rejected | KS3 | The scan held back because lock order "follows the planner". `dt/decision/sql/issue.sql:26-88` already orders six locks in one statement with `CROSS JOIN (SELECT count(*) FROM <previous step>)` |
| C4 batch pages | verified: 20 and 17 per page | K5 | Missed by the scan: Commit re-reads every page with 3 RT each (`tc/manifest.rs:18-23`), so a page costs 23, not 20 |
| C5 Begin and Commit trims | verified item by item | K3, KS4 | `pending.sql` folds into `abandon_stale.sql` instead of mapping a unique violation; the receipt pair goes with KS4 |
| C6 one-command API-only save | verified: 49 to 25 | K2 | 9 with KS3, K3 and K4 (8 with KS4), where the scan estimated about 15 |
| C7 pins | verified | K7, K8 | The cap is deleted, not narrowed to live pins: `uq_checkpoint_pins_live` already bounds live readers per run |
| C8 purges leave when done | verified | KS6 item 4 | Three test assertions on `completed_at` change with it |
| C9 `page_ids` arrays stay | verified | section 4 | No change |
| C10 identifiers out of TEXT | verified, incomplete | KS5, KS4 | Also a task's `api:<fleet uuid>` scope (`dc/plan.rs:290`) and `runner.decision_calls.assessment_key` (`dt/decision/context.rs:78-92`) |
| C11 one implementation | verified, undercounted | KS2 | The chain walk is in 10 files, not 9; 18 verbs exist twice and 41 statement pairs are near-duplicates, so the merge is the schema's `owner_id`, not a list of shared files |
| C12 keep one table, drop the fleet key | verified | KS2, KS6 item 1 | `fleet_id` itself goes with the owner row; the scan kept it for the task composite key |
| C13 task row read once | corrected | K7 | The scan's form, `read.sql` with `FOR UPDATE OF t`, pairs a row re-read after a lock wait with joined rows chosen before the wait (`dt/sql/read.sql:17-25`). The locked row's own columns are enough |
| C14 objects register reads once | verified | K6 | Same duplicate read on Uploads and on the task owner |
| C15 restore reads the root with the plan | verified | K3 row 5 | No change |
| C16 head off `thread.turns` | verified | KS1 | Same defect on `fleet.durable_tasks` through `idx_durable_task_checkpoint_cleanup` (`schema/20261108125000_fleet_durable_tasks.sql:77-78`); one owner table serves both |
| C17 host lock strength | verified | K10 | `lock_host.sql` can drop to `FOR NO KEY UPDATE` as well; the task guard takes no host lock at all |

Not in the scan: the save-notice walk on every Commit (K4), the sweeps (K9), the heartbeat's empty park clear and the uncalled `record_choice.sql` (K11), the task-side receipt leak (KS4), the unindexed base cascade (KS6), and the PinRelease command after every Adopt (K3 row 7).

## 7. Sign-off sheet

| id | change | saving | risk | sign-off |
|---|---|---|---|---|
| KS1 | Owner row holds the head for turns and tasks | −5 RT per API-only save on head state; 0 writes to `thread.turns` per save | medium | ☐ yes ☐ no |
| KS2 | One implementation over `owner_id` | about 39 statement files; 11 indexes to 7 | high | ☐ yes ☐ no |
| KS3 | One guard statement, no lone clock reads | −24 RT per API-only save; −11 per file command | medium | ☐ yes ☐ no |
| KS4 | Retry key on the checkpoint row | −2 RT per Begin; a task-side leak closed | medium | ☐ yes ☐ no |
| KS5 | Identifiers out of TEXT | rule adherence; no round trips | medium | ☐ yes ☐ no |
| KS6 | Constraint and index repairs | −1 index entry per insert; purges bounded | low | ☐ yes ☐ no |
| K1 | No resume probe for a turn with no checkpoint | −12 RT per assignment | low | ☐ yes ☐ no |
| K2 | API-only save in one command | 49 to 9 RT (25 on today's guard) | medium | ☐ yes ☐ no |
| K3 | Files-path re-reads and empty statements | −3 per Begin, −14 per restore | low | ☐ yes ☐ no |
| K4 | Marker column for the save notice | −1 RT per Commit and an unbounded read | low to medium | ☐ yes ☐ no |
| K5 | Pages in batches | 23 per page to 10 per frame | medium | ☐ yes ☐ no |
| K6 | RETURNING on Objects and Uploads | −1 RT per batch | low | ☐ yes ☐ no |
| K7 | Task re-reads | −6 per Plan, −4 per Commit | medium | ☐ yes ☐ no |
| K8 | Reader-pin cap removed; unnamed numbers listed | −1 RT per Read; a permanent refusal removed | low | ☐ yes ☐ no |
| K9 | Sweeps in sets | −16 RT per 4 purges; −9 per due turn | low to medium | ☐ yes ☐ no |
| K10 | Host lock strength | lock waits, no round trips | medium | ☐ yes ☐ no |
| K11 | Heartbeat without the empty park clear | −1 RT per beat | low | ☐ yes ☐ no |

## 8. What was not verified

- Every count is static. No statement was run; `pg_stat_statements` through `rustd/crates/daemon/afd_db/src/test_util/statements.rs` (`counted_database`, `Window::open`, `Ran::total`, `Ran::calls_containing`, `transactions_begun`) is what turns each count into a test.
- unverified: the heap-only update ratio on `thread.turns` and `fleet.durable_tasks` (KS1); `pg_stat_user_tables` over a save loop settles it.
- unverified: the round trips of the decision path (`dt/decision/**`); only its tables' columns, keys and the `assessment_key` format were read. `dt/decision/sql/record.sql` and `record_payload.sql` look like one write split in two; `dt/decision/record.rs` settles whether they share a transaction.
- unverified: the type of `action_group_id` (KS5), the JSON snapshots on `runner.decision_calls` (section 2), the runner's minting site for a decision `operation_id` (section 2).
- unverified: how many recovery boundaries a turn crosses (K2), the turn owner's page size (K5), `lock_storage` on a missing workspace (K9), every assignment path stamping through `assign_turn_head.sql` (K1), the pin generation copies (KS2), the uses of `owned.snapshot` (K7), the refusal recorder's callers (K4).
- The first save in a workspace adds the checkpoint key's insert and a re-read (`dt/storage/keys.rs:186-210`); the counts above are for a workspace that already has its key.
- The "after" statement and file counts are design counts; the 60-file figure in KS2 is an estimate from the listed verbs.

