# M276_001: Measure and reduce runner waits

**Prototype:** v2.0.0
**Milestone:** M276
**Workstream:** 001
**Date:** Jan 02, 2027
**Status:** IN_PROGRESS
**Priority:** P1, shell p95 exceeds the measured overall p99.
**Categories:** DOCS, INFRA, OBS, SKILL
**Batch:** B1, one runner branch
**Depends on:** none
**Provenance:** LLM-drafted (GPT-6, Jan 02, 2027)
**Canonical architecture:** `docs/architecture/observability.md`, run timing

## Overview

**Goal:** A live daemon with no caller wait returns its handle after a 100 ms inline budget capped by max_yield, explicit waits keep their previous clamp, and a save that settles before work ends reports zero outstanding wait.

E.2 (v0.695.0 and v0.705.0, 12,920.8 s), redacted `evidence/e2_harvest.json` lines 119–138 and 497–532, reports shell turn p95 33.18 s (254) and overall p99 32.80 s (1,347). The five-second wait is a testable contributor, insufficient to explain the tail.

A shell server that stays running can hold a turn for five seconds before the next tool. A checkpoint can also overlap that turn. Time these independently and remove avoidable copying on both sides of a save.

    launch -> inline wait -> background handle -> caller probes readiness
    snapshot -> upload -> commit -> receipt
       work alongside save -------> wait for outstanding publication

## PR Intent & comprehension handshake

- **PR title (eventual):** Reduce daemon waits and checkpoint copies, trace exposed delays
- **Intent (one sentence):** Give the agent control sooner on explicit daemon launches and let operators distinguish provider time, checkpoint waits and delivery delay.
- **Authoring handshake:** One pull request (PR) including deployment verification procedures. ASSUMPTIONS I'M MAKING: the caller opts into background behavior with `daemon=true`. Keep explicit waits and exclude durable goal logic.
- **Implementer handshake:** recorded in the Pull Request Session Notes before implementation.

## Implementing agent — read these first

1. `rustd/guffbolt/src/tools/process/run_command.rs` — foreground and background handoff.
2. `rustd/crates/runner/afr_supervisor/src/recovery/restore/mod.rs` — reader custody and history root.
3. `rustd/crates/runner/afr_supervisor/src/run_loop/recovery_boundary.rs` — publication barrier.
4. `docs/architecture/observability.md` — clocks and joins.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/active/M276_001_P1_DOCS_INFRA_OBS_SKILL_MEASURE_AND_REDUCE_RUNNER_WAITS.md` | CREATE | Open here and remove at completion into Notion |
| `rustd/guffbolt/src/tools/process/run_command.rs` | EDIT | Select omitted wait and report elapsed time |
| `rustd/guffbolt/src/tools/process/mod.rs` | EDIT | Explain daemon default |
| `rustd/guffbolt/tests/public_api/process/exec_fake.rs` | EDIT | Pause time and check explicit waits and exits |
| `rustd/crates/runner/afr_agent/tests/golden/offered_tools.json` | EDIT | Pin the offered description |
| `rustd/crates/runner/afr_supervisor/src/recovery/catalog/mod.rs` | EDIT | Borrow history chunk type |
| `rustd/crates/runner/afr_supervisor/src/recovery/catalog/pages.rs` | EDIT | Zip keys with borrowed slices |
| `rustd/crates/runner/afr_supervisor/src/recovery/restore/history_tests.rs` | CREATE | Assert pointer identity |
| `rustd/crates/runner/afr_supervisor/src/recovery/mod.rs` | EDIT | Correlate publication and upload by run |
| `rustd/crates/runner/afr_supervisor/src/recovery/session.rs` | EDIT | Correlate publication and upload by run |
| `rustd/crates/runner/afr_supervisor/src/recovery/turn/pause_tests.rs` | EDIT | Assert failed save timing and owner |
| `rustd/crates/runner/afr_supervisor/src/recovery/turn/session.rs` | EDIT | Correlate publication and upload by run |
| `rustd/crates/runner/afr_supervisor/src/recovery/uploads.rs` | EDIT | Copy only missing storage bytes and include run ID |
| `rustd/crates/runner/afr_supervisor/src/recovery/restore.rs` | DELETE | Move module beside its children per Clippy |
| `rustd/crates/runner/afr_supervisor/src/recovery/restore/mod.rs` | CREATE | Move first unique buffer and record run |
| `rustd/crates/runner/afr_supervisor/src/recovery/restore/history.rs` | CREATE | Isolate verified reconstruction and shared chunks |
| `rustd/crates/runner/afr_supervisor/src/recovery/capture.rs` | EDIT | Pass task run ID to publication event |
| `rustd/crates/runner/afr_supervisor/src/recovery/turn/capture.rs` | EDIT | Pass turn run ID to publication event |
| `rustd/crates/runner/afr_supervisor/src/run_loop/mod.rs` | EDIT | Log run, turn and fleet together |
| `rustd/crates/runner/afr_supervisor/src/run_loop/recovery_boundary.rs` | EDIT | Time the outstanding join only |
| `rustd/crates/runner/afr_supervisor/src/run_loop/recovery_boundary_tests.rs` | EDIT | Exercise overlap and end-first waits |
| `rustd/crates/runner/afr_supervisor/src/run_loop/tests/timing.rs` | EDIT | Assert acquired identifiers |
| `docs/architecture/config_reference.md` | EDIT | Document TL02 |
| `docs/architecture/observability.md` | EDIT | Document correlated events |
| `.agents/skills/aft-readiness/reliability.md` | EDIT | Add replay and release checks |
| `./VERSION` | EDIT | Synchronize one release number from the latest base |
| `rustd/Cargo.toml` | EDIT | Synchronize one release number from the latest base |
| `rustd/Cargo.lock` | EDIT | Synchronize one release number from the latest base |
| `cli/package.json` | EDIT | Synchronize one release number from the latest base |
| `scripts/soak_evidence.py` | CREATE | Reconcile counts and optional complete per-run intervals offline |
| `scripts/soak_evidence_test.py` | CREATE | Check mismatches and overlapping windows |
| `rustd/crates/runner/afr_supervisor/src/run_loop/tests/recovery/ownership/live.rs` | EDIT | Exclude skipped publication from delay |
| `rustd/crates/runner/afr_supervisor/src/run_loop/tests/recovery/ownership/files.rs` | EDIT | Check exposed publication wait |
| `rustd/crates/runner/afr_supervisor/src/recovery/tests/restore/success.rs` | EDIT | Check full restore receipt and pin |

## Applicable Rules

- **code.md** — HLP, NDC, NRC, NLG.
- **languages/rust.md** — RS-BORROW, RS-RACE, RS-UNWRAP, RS-BIND.
- **tests.md** — TEST-REDGREEN, TEST-NEG, TEST-OUTCOME, TEST-GOLDEN.
- **languages/python.md** — PY-PARSE, PY-WITH, PY-BOUNDARY, PY-EXCEPT.
- **domains/logging.md** — LOG-FIELDS, LOG-SECRET, LOG-EVENT, LOG-HOIST.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|---|---|---|
| File & Function Length | yes | keep files within 350 lines and functions within 50 or methods within 70 |
| work and pr | yes | check scope and run the declared commands |
| public surface | no | preserve protocols, deployed configuration and tool arguments |

## Prior-Art / Reference Implementations

Mirror `rustd/guffbolt/tests/public_api/process/exec_fake.rs`, `rustd/crates/runner/afr_supervisor/src/recovery/source/task.rs` ownership transfer and `rustd/crates/runner/afr_supervisor/src/run_loop/tests/timing.rs`.

## Sections (implementation slices)

### §1 — Hand control back for daemons

Only change an omitted inline wait for an explicit daemon. Use the audit's 100 ms trial within max_yield. Retain inline exit and background process notifications. Describe the probe requirement to the caller. Measure the observed wait and selected budget without logging commands.

- **Dimension 1.1** — DONE — short daemon budget → Test `daemon_uses_short_wait_only_when_omitted` (unit): persistent fake server returns its process handle in 100 ms, an explicit longer wait wins.
- **Dimension 1.2** — DONE — early process failure → Test `daemon_reports_early_failure_inline` (unit): a nonzero exit inside the wait returns its code.
- **Dimension 1.3** — DONE — foreground regression → Test `run_command_clamps_wait_ms_before_async_to_max_yield` (unit): an absent foreground budget stays at five seconds and a request above the maximum is clamped.

### §2 — Keep checkpoint bytes under existing custody

Borrow catalog slices until a missing object needs owned bytes. Move the first uniquely owned history chunk into the restore buffer. Append subsequent chunks in order and still verify every digest before returning. Never retain plaintext outside existing zeroizing buffers.

- **Dimension 2.1** — DONE — borrow history → Test `history_borrows_catalog_bytes_before_registration` (unit): the catalog exposes the original allocation.
- **Dimension 2.2** — DONE — restore → Test `nonempty_history_is_decrypted_and_checked_against_its_manifest_root` (unit): authenticated history returns the original bytes.
- **Dimension 2.3** — DONE — fail closed → Test `matching_ciphertext_descriptor_does_not_bypass_a_failed_authentication_tag` (unit): altered content is refused.
- **Dimension 2.4** — DONE — preserve shared data → Test `history_reuses_owned_bytes_and_preserves_shared_chunks` (unit): the first private chunk moves and a repeated shared chunk remains intact.

### §3 — Account for elapsed time and qualification

Join existing provider correlation IDs to the worker run and issued turn. Record the last outstanding wait when work ends before publication. Preserve the existing barrier and the earlier run segment definitions. Add one reproducible decision procedure for the readiness operator.

- **Dimension 3.1** — DONE — delivery join → Test `test_run_completed_logs_its_segments` (unit): acquisition matches the assigned run_id, turn_id, fleet_id and terminal timing.
- **Dimension 3.2** — DONE — no early release → Test `a_boundary_finding_a_publication_running_skips` (unit): the second publication skips until the owner releases.
- **Dimension 3.3** — DONE — incomplete observations → Test `reconcile_soak` (manual): replay the redacted harvest, require unresolved counts 171 and 258 and refuse qualification on five seconds at 16 concurrent fleets.

- **Dimension 3.4** — DONE — distinguish publication overlap → Test `publication_join_measures_only_the_remaining_wait` (unit): under a paused clock, a pending save records the time after work ends and a finished save reports zero. If work ended during quiescence, measure only from publication start. No event for a skipped save.
- **Dimension 3.5** — DONE — reject ambiguous attempts → Test `test_duplicate_run_refused` (unit): repeated run identity fails rather than multiplying observed fleet time.
- **Dimension 3.6** — DONE — merge simultaneous intervals → Test `test_overlap_counts_each_fleet_once` (unit): overlapping children of one fleet count once and endpoints meeting at one timestamp never add a fleet.
- **Dimension 3.7** — DONE — withhold qualification → Test `test_partial_summary_is_inconclusive` (unit): missing terminal and admission rows yield an inconclusive result.

Run `python3 scripts/soak_evidence.py evidence/e2_harvest.json` using the owner-uploaded aft-readiness-695-redacted.zip, extracted in the shared workspace. Record counts and exit status in PR Session Notes. Require 171 unmatched admissions and 258 streams missing terminal observations, with nonzero exit.

Pair `--issued PATH` from the daemon with the separate observer file. Optional `--runs PATH` consumes JSON Lines (one run_id, fleet_id, turn_id, start_ms, end_ms per row, milliseconds from one steady-window origin). Use `--duration-ms` for that whole window. Count half-open intervals by distinct fleet. Output only aggregate counts, durations and status. Subtract bucket admissions from summary admissions and observed terminal frames from observed streams. For the optional normalized run journal, match acquisition and closure by unique run ID, using turn and fleet from the same attempt. Require full interval coverage. An operator joins provider correlation_id and runner_run_issued on that same run before interpreting fleet.delivery stage and lane. Never match by time alone. The operator keeps the aggregate result outside Git and separately proves scheduled and sustained capacity after deployment using the readiness procedure.

## Interfaces

Keep shell arguments and process result sentences stable. A process ID requires a successful probe before the agent reports readiness. Preserve API, storage, wire encoding and runner admission.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|---|---|---|---|---|
| bind fails | failure | early exit | inline exit status | `daemon_reports_early_failure_inline` |
| bad tag | security | invalid bytes | refuse restore | `matching_ciphertext_descriptor_does_not_bypass_a_failed_authentication_tag` |
| busy owner | capacity | second save | skip optional attempt | `a_boundary_finding_a_publication_running_skips` |
| missing records | failure | partial archive | withhold capacity | `reconcile_soak` |
| duplicate | failure | mismatched attempt | refuse counts | `test_duplicate_run_refused` |

## Invariants

1. The maximum wait bounds every inline wait through `min`.
2. Existing reader pins, history digest verification and publication receipts gate success.
3. No new tenant data or command text goes into event fields.

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|---|---|---|---|---|---|
| `command_inline_wait_measured` | operator | process wait ends | run_id, daemon, explicit_wait, backgrounded, budget_ms and wait_ms from post-spawn to inline return | omit arguments | `daemon_uses_short_wait_only_when_omitted` |
| `checkpoint_upload_measured` | operator | upload ends | run_id, counts and durations | no contents | `a_run_that_ends_while_its_save_publishes_still_waits_for_the_commit` |
| `checkpoint_publication_failed` | operator | publication fails | run_id, owner_kind, publish_ms, error_code | no message or contents | `a_publication_failing_after_resume_keeps_the_previous_generation` |
| `checkpoint_restore_measured` | operator | checkpoint completes | run, generation and duration | omit bytes | `restore_verifies_base_and_overlay_before_writing_a_fresh_workspace` |
| `checkpoint_published` | operator | save committed | run_id, generation, publish_ms including upload | omit contents | `a_run_that_ends_while_its_save_publishes_still_waits_for_the_commit` |
| `run_acquired` | operator | worker starts | run_id, turn_id, fleet_id | identifiers only | `test_run_completed_logs_its_segments` |
| `checkpoint_publication_joined` | operator | publication settles | run, wait_ms | no contents | `publication_join_measures_only_the_remaining_wait` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|---|---|---|---|---|
| R1 | Daemon timing (§1) | `cd rustd && cargo test -p guffbolt --features tools --test public_api process::exec_fake` | exit 0 | P0 | PASS |
| R2 | Restore verification (§2) | `cd rustd && cargo test -p afr_supervisor --all-features --lib recovery` | exit 0 | P0 | PASS |
| R3 | Timing (§3) | `cd rustd && cargo test -p afr_supervisor --all-features --lib run_loop` | exit 0 | P0 | PASS |
| R4 | Evidence reconciliation (§3) | `python3 scripts/soak_evidence_test.py` | exit 0 | P0 | PASS |
| S1 | Lint | `make lint-all` | exit 0 | P0 | |
| S2 | Unit | `make test-unit` | exit 0 | P0 | |
| S3 | Integration | `make test-integration` | exit 0 | P0 | |
| S4 | Version | `make check-version` | exit 0 | P0 | PASS |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | 13 findings across all refs, origin/main clean. Check PR range separately. |

## Dead Code Sweep

N/A: no files deleted.

## Out of Scope

Durable goal authoring is out of scope. No scheduler, admission, permission, threshold, release workflow or storage format changes. Hosted qualification follows deployment and requires actual event evidence.

## Product Clarity (authoring record)

N/A: no dashboard or command-line surface.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** one patch with isolated shell, storage and observation tests.
- **Alternatives considered:** lowering every shell wait breaks foreground commands. Skipping empty saves risks history loss. Global caching changes memory and isolation.
- **Patch-vs-refactor verdict:** patch because existing worker and checkpoint boundaries are sufficient.

## Discovery (consult log)

- **Consults** — Indy requested one PR after the audit of c681b43a1a. Apply the base version rule once before push. Preserve the decision engine.
- **Model reviews** — GPT-6, stages 5–9. Accepted all findings, including duplicates. Stage 5 (3), 6 (3), 7 (13), 8 (2), 9 (12). Added an independent expected assignment set, full restore logging test, timing semantics, runnable test filters, file-specific scope, baseline and journal procedure. No contested findings.
- **Open blockers** — production percentiles require matched receipts.
- **Deferrals and transfers** — none.
- > Owner (Indy, Jan 02, 2027: 11:11 AM IST (05:41 AM UTC)): "Other than the others start on the others and upon deploy prove that it works, I just need 1 PR - create specs as you need but all in 1 PR"
- > Owner (Indy, Jan 02, 2027: 11:11 AM IST (05:41 AM UTC)): "Include the checker and its tests in the PR"
- > Owner (Indy, Jan 02, 2027: 11:11 AM IST (05:41 AM UTC)): "Up to $150 and 4 hours on hosted dev"
