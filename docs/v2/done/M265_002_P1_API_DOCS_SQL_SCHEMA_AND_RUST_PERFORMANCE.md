<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M265_002: Cut chat, task, billing, auth, and checkpoint SQL round trips

**Prototype:** v2.0.0

**Milestone:** M265

**Workstream:** 002

**Date:** Dec 06, 2026

**Status:** DONE

**Priority:** P1, one plain chat message costs 41 + N_chat + K Round Trips (RT), and live durable task checkpoints leak retry keys and purge rows

**Categories:** API, DOCS

**Batch:** B2, follows M265_001 in Pull Request (PR) #896; Section 1 and Section 2 land before M265_001 §4

**Depends on:** M265_001 (active in PR #896); signed by Indy on Dec 06, 2026 at 05:11 PM India Standard Time (IST) (11:41 Coordinated Universal Time (UTC))

**Canonical architecture:** `docs/reviews/m265-schema/SIGNOFF.md`; `docs/reviews/m265-schema/second-review.md`; `.orly/standards/domains/sql.md`

---

## Overview

**Goal (testable):** One plain chat message runs in 20 RT or fewer, every signed SQL and Foreign Key (FK) refactor proves better `EXPLAIN (ANALYZE, BUFFERS)` plans, and live security and checkpoint leaks close.

**Problem:** Static and live code audits at `6e02193fb` found four classes of waste and risk:

1. An ungated checkpoint resume probe spends 12 RT and 6 row locks on every chat message with resume turned off.
2. N + 1 tool-call reads, per-row billing triggers, dual connection checkouts, and compaction-blind history scans grow cost with thread length.
3. Missing or broken FKs force manual lock protocols (`model.tenant_models` to `vault.secrets`), unindexed workspace cascades (`memory.entries`), and JSON text matching (`fleet.approval_gates`).
4. Live durable task checkpoints leak retry receipts (`D1`), keep completed purge rows forever (`D2`), and `authorize_workspace.sql` still leaves unaudited claim-only arm C open (`R9`).

**Solution summary:** Close arm C and live defects (`D1` through `D6`) first, cut live chat and task hot paths with batched SQL and `EXPLAIN (ANALYZE, BUFFERS)` checks, fold shared thread-holder proofs and `resume_context` deletion into M265_001 §4, then land schema, FK, Heap-Only Tuple (HOT) index, billing, identity, and Universally Unique Identifier version 7 (UUIDv7) refactors.

**Design flow:**

```text
Section 1 (no schema): R9 arm C + live chat trims (T1+K1, T2, T6, NEW-4, NEW-6, NEW-7)
Section 2 (no schema): live defects (D1-D5) + invented limits (F13, 64, 100, 64x4) + live trims (F4, F7-F9, I2A, I5-I7, I9, NEW-3)
Section 3 (rides M265_001 §4): S1 proof text + S2 drop resume_context + T3, T4, T5, NEW-2 compaction filter, T9, F1, F2, S4, S5 cheaper
Section 4 (schema): S10+NEW-8 usage ledger + S7+NEW-9 HOT run indexes + S11 gate grant_id + S12+NEW-1 scope FKs + S13 decision FK
Section 5 (schema): S14 lighter I11+I12 identity + S15 corrected secret_id FK + S16 UUIDv7 batch + S17 constraints + NEW-5/NEW-10 Rust trims
```

## PR Intent & comprehension handshake

- **PR title (eventual):** Ships in PR #896 beside M265_001 (title change waits on Indy).
- **Intent (one sentence):** Cut statement round trips, fix live security and checkpoint leaks, normalize broken FKs and indexes, and verify every SQL refactor with before and after `EXPLAIN (ANALYZE, BUFFERS)` plans.
- **Authoring handshake:** Indy signed Option A at Dec 06, 2026 05:11 PM IST (11:41 UTC): cut SQL statements with query and FK refactors, verify Rust and SQL performance with before and after `EXPLAIN` plans, and report every change. ASSUMPTIONS I'M MAKING: 1. Hold `K4`'s new column on `thread.threads` and keep existing checkpoint retention/pin counts until Indy picks single numbers. 2. Keep `~/Projects/docs`, release `VERSION`, and GitHub PR metadata untouched until Indy confirms. 3. Schema files are edited in place per `domains/sql.md` SCH.
- **Implementer handshake:** Recorded in `docs/reviews/m265-schema/execution-report.md` before each section starts.

## Applicable Rules

- **`domains/sql.md`**: SCH (edit schema files in place), SQL-FILE, SQL-ID, SQL-LOCKCLOCK, SQL-ONEKEY, SQL-PLAN (`EXPLAIN (ANALYZE, BUFFERS)`), SQL-READER, SQL-RETRYKEY.
- **`languages/rust.md`**: traits, borrow over `clone()`, zero `unwrap`, File Length Limit (FLL) of 350 lines per file, 50 per function, 70 per method.
- **`tests.md`**: every defect and refactor carries a failing-before-fix or behavioral proof test and negative cases.

## Sections (implementation slices)

### §1: Security R9 arm C and live chat hot-path trims

Close unaudited claim-only owner access (arm C) in `afd_tenant/src/workspace/sql/authorize_workspace.sql` at 0 RT.
Gate `turn_checkpoints.resume` on `checkpoint_resume_enabled()` (`T1+K1`, 12 to 0 RT), skip `finished_calls` on first runs (`T6`, 1 to 0 RT), batch `calls_of` per history page on one connection (`T2` + `NEW-4`, N_chat + P to 2P), clean up `tool_detail/store.rs` (`NEW-6`), and drop the redundant `runner.runners` subquery in `select_ledger_candidates.sql` (`NEW-7`).

- **Dimension 1.1**: arm C refused → DONE — Test `integration_an_api_key_whose_creator_is_gone_is_refused` (integration): deleted creator with matching claim is refused on workspace routes.
- **Dimension 1.2**: checkpoint probe gated → DONE — Test `integration_plain_chat_with_resume_off_skips_checkpoint_probe` (integration): plain chat assignment with `resume_from_checkpoint = false` skips `turn_checkpoints.resume` and `finished_calls`.
- **Dimension 1.3**: batched calls and single connection → DONE — Test `test_history_batches_calls_per_page_on_one_connection` (unit + `EXPLAIN`): 50 finished turns read calls in 1 query per page, not 50 queries.
- **Dimension 1.4**: ledger candidates and tool detail trims → DONE — Test `integration_ledger_candidates_plan_uses_joined_host_labels` (`EXPLAIN`) and `tool_detail::store` unit tests: no nested `runner.runners` lookup and direct `serde_json` encoding.

### §2: Live defects, invented limits, and live task/memory/identity trims

Fix live durable task checkpoint leaks `D1` (sweep task retry receipts) and `D2` (`DELETE` acknowledged purges), plus `D3` (live reader pins only, drop cap 64 and `BATCH = 100`) and `D5` (`report/row.sql` `SQL-LOCKCLOCK`).
Drop invented limits `MAX_SCHEDULES_PER_FLEET = 32` (`F13`, -3 statements) and `for page in 0..64` (`durable_task.rs:164`).
Apply live statement trims: `F7` (memory load 4 to 1 RT), `F8` (batched memory save), `F9` (fleet read), `F4` (task renewal 13 to 9 RT), `NEW-3` (strip dead human/candidate reads from task `durable_task_inputs`), `I2A`, `I5` (member remove 6 to 2 RT), `I6` (invite accept 7 to 4 RT), `I7` (workspace create 3 to 2 RT), and `I9` (drop `cli_credentials.tenant_id`).

- **Dimension 2.1**: live checkpoint leaks closed → DONE — Test `integration_task_checkpoint_maintenance_sweeps_receipts_and_deletes_purges` (integration): task sweep removes task retry keys and purge acknowledgement deletes purge rows.
- **Dimension 2.2**: live pin count and lock clock fixed → DONE — Test `integration_restore_past_64_released_pins_succeeds` (integration): 65th restore succeeds after prior pins release; `report/row.sql` reads `clock_timestamp()` after locking `t`.
- **Dimension 2.3**: schedule cap removed → DONE — Test `integration_fleet_creates_more_than_32_schedules` (integration): 33rd schedule succeeds without advisory lock or count queries.
- **Dimension 2.4**: live trims green with `EXPLAIN` → DONE — Integration suites across `afd_memory`, `afd_fleet`, `afd_tenant`, and `afd_identity` pass with verified RT reductions and `EXPLAIN (ANALYZE, BUFFERS)` evidence.

### §3: Shared proofs, zero-bloat threads, compaction filter, and checkpoint guards

Land alongside M265_001 §4: shared thread-holder SQL proof (`S1`), delete `thread.threads.resume_context` and `ReportCheckpoint.last_response` (`S2`), single-statement tool records (`T3`, 5 to 1 RT), push fold-waits frame (`T4`, K to 1 RT), autocommit plain chat report (`T5`, 3 to 1 RT), daemon compaction load + `sequence > covered_through` history filter (`NEW-2`, beats `T8`), web trim (`T9`), `F1` lock fold, `F2` + `S4` one-statement checkpoint guard, `S5` cheaper shared SQL walks and drift fixes, `K6`, `K7`, and `K9`.

- **Dimension 3.1**: `resume_context` removed and `S1` shared proof green → DONE — Test `git grep resume_context` returns no product hits and M265_001 §4 Dimensions pass.
- **Dimension 3.2**: compaction watermark trims history → DONE — Test `integration_chat_history_skips_turns_covered_by_compaction` (integration + `EXPLAIN`): 100 turns with `covered_through = 95` reads only 5 turns and runs 0 runner `ContextLoad` verbs.
- **Dimension 3.3**: single-statement tool records, push fold, and autocommit report → DONE — Integration tests prove `T3`, `T4`, and `T5` with lock safety preserved.
- **Dimension 3.4**: unified checkpoint guard and walks → DONE — Integration tests prove `S4`, `S5` drift fixes (`pin_release` fence and database clock), `K6`, `K7`, and `K9`.

### §4: Usage ledger, HOT run indexes, approval grants, and scope FKs

Refactor `billing.usage_lines` to key on `run_id`, drop `billing.runs_daily`, merge 4 triggers into 1 `SECURITY DEFINER` statement trigger with `COALESCE(EXCLUDED.fleet_name, d.fleet_name)` (`S10` + `NEW-8`).
Stop writing per-run rows to `runner.history`, add `settled_at` and `billed_at` on `thread.runs`, and replace both `run_expires_at` indexes with HOT-safe partial indexes (`S7` + `NEW-9`).
Add `approval_gates.grant_id UUID` FK (`S11`), composite `(fleet_id, workspace_id)` FKs on `fleet.triggers` and `memory.entries` (`S12` + `NEW-1`), and composite deferred FK on `model.platform_models` (`S13`).

- **Dimension 4.1**: billing trigger runs 4 internal statements for N lines → DONE — Test `integration_usage_lines_single_trigger_and_fleet_name_preserved` (`EXPLAIN` + `pg_stat_get_xact_tuples_updated`): 20 lines update counters once and NULL `fleet_name` never erases an existing name.
- **Dimension 4.2**: run renewals are real HOT updates → DONE — Test `integration_run_renewals_are_hot_updates_and_runner_history_skips_runs` (`pg_stat_user_tables.n_tup_hot_upd` + `EXPLAIN`): renewals increment `n_tup_hot_upd` and `delete_runner_if_in_state` handles expired unbilled runs.
- **Dimension 4.3**: gate grant FK, scope FKs, and decision FK verified → DONE — Integration tests (`grant_id_queries_use_open_and_cascade_indexes`, `test_scope_fks_enforce_workspace_match_and_cascade_through_indexes`, `ownership.rs`) + `EXPLAIN` prove index scans on `approval_gates.grant_id`, `memory.entries` workspace cascade, `fleet.triggers`, and `platform_models` without the definer trigger.

### §5: Identity single grant, vault secret FK, UUIDv7 batch, and Rust ID performance

Land lighter `I11` (`identity.users.home_tenant_id UNIQUE`, membership is the only grant) and `I12` (`Owned`) (`S14`).
Replace `model.tenant_models.secret_ref` with `secret_id UUID REFERENCES vault.secrets(id)` plus `ON DELETE SET NULL (workspace_id, secret_id)` on `fk_tenant_models_workspace` (`S15` corrected).
Ship `F11` (`fleets.tenant_model_id UUID` deferred FK), `F12` (`call_run_id UUID`, `call_number BIGINT`), `KS5` (`scope_id UUID`, `action_group_id UUID`), `U1` comment (`S16`), `S17` constraints (including all 3 boolean `DEFAULT`s), `NEW-10` target enum decoding, and `NEW-5` (`Uuid7` compact representation if zero-regression across crates).

- **Dimension 5.1**: membership is the single access grant → DONE — Test `integration_identity_grants_only_through_membership` (integration): `home_tenant_id` never grants access without a membership row; member fleet read and models read run 1 identity statement each.
- **Dimension 5.2**: secret FK works for both secret delete and workspace delete → DONE — Test `integration_secret_fk_refuses_in_use_and_allows_workspace_delete` (integration): deleting an in-use secret fails with `23503` in 1 RT (0 preparatory queries, 0 explicit transactions); unreferenced delete runs 1 RT; deleting its workspace nulls `(workspace_id, secret_id)` and succeeds.
- **Dimension 5.3**: UUIDv7 and constraint batch green → DONE — `git grep '::uuid'` finds zero product SQL text-to-UUID casts; `F11`, `F12`, `KS5`, `S17`, `NEW-10` (`StoredTarget`), and `NEW-5` (zero-intermediate-alloc `Uuid7` `Decode`/`Deserialize` + direct hex `to_bytes`, keeping 16-byte `Box<str>` so async futures stay compact) unit and integration suites pass.

## Acceptance Rubric

| # | Criterion | Verify | Expected | Priority |
|---|---|---|---|---|
| R1 | Every SQL and FK refactor has BEFORE and AFTER `EXPLAIN (ANALYZE, BUFFERS)` | `docs/reviews/m265-schema/execution-report.md` | Every hot query proves index/HOT/RT improvement | P0 |
| R2 | All M265_002 Dimensions 1.1 through 5.3 pass | `make test-unit && make test-integration` | 0 failures | P0 |
| R3 | All workspace linters, OpenAPI drift, and gates pass | `make lint-all && make check-version && orly gate verify` | exit 0 | P0 |

## Product Clarity (authoring record)

N/A: internal schema, SQL, security, and Rust runtime performance workstream with OpenAPI updates noted for Indy's docs approval.

## Discovery (consult log)

- **Reviews**: Four Fable 5.2 area reviews and devil's-advocate verdicts in `docs/reviews/m265-schema/review-evidence.json`, consolidated in `SIGNOFF.md`, then independently audited against `6e02193fb` in `docs/reviews/m265-schema/second-review.md`.
- **Owner sign-off**: Indy signed Option A at Dec 06, 2026 05:11 PM IST (11:41 UTC), approving query and FK refactors with BEFORE and AFTER `EXPLAIN` plans.
- **Dev DB drop**: Indy confirmed at Dec 06, 2026 07:51 PM IST (14:21 UTC) that inline schema edits require dropping and re-migrating the dev database ("go").
- **Global allocator**: Indy approved adding `mimalloc` at Dec 06, 2026 09:25 PM IST (15:55 UTC) ("include mimalloc in this PR") for `agentsfleetd` and `agentsfleet-runner`.
- **Benchmark targets and merge**: Indy approved adding `make bench-sql` at Dec 06, 2026 10:47 PM IST (17:17 UTC) ("make bench-http, bench-recovery and the explain added as bench too so we can re run it later"). He also authorized moving `M265_002` to `done/` and merging PR #896 once Continuous Integration (CI) and Greptile are green (Dec 06, 2026 10:42 PM IST (17:12 UTC)).
