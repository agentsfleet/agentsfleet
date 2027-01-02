# M275_001: Verify durable task outcomes

**Prototype:** v2.0.0
**Milestone:** M275
**Workstream:** 001
**Date:** Jan 02, 2027
**Status:** IN_PROGRESS
**Priority:** P1, tasks lose progress or stop with unclear evidence.
**Categories:** API, DOCS, UI
**Batch:** B1, one coordinated change
**Depends on:** none
**Provenance:** agent-generated from the approved durable task audit
**Canonical architecture:** `docs/architecture/durable_task_readiness.md` §Proposed ownership

## Intent

**Goal:** A task resumes from one answered question and finishes only with current evidence.
**Problem:** A question can look pending after its answer, and a saved file can disagree with a completion report.
**Solution summary:** Store the answer with its continuation, preserve safe guest links and check completion against the recorded assessment and save.
**Design flow:** Incoming resolution or report → lock scope → verify and write → publish after commit → display the recorded outcome.

## PR Intent & comprehension handshake

- **PR title (eventual):** Preserve durable task evidence across questions and checkpoints
- **Intent (one sentence):** Keep verified work accessible and show which questions still require action.
- **Authoring handshake:** Implement targeted safeguards in the audit branch with regressions and an additive schema.
- **ASSUMPTIONS I'M MAKING** Existing valid clients and saves keep working. The hosted soak needs a separate deployed environment.
- **Implementer handshake:** The one approved branch carries the audit, fixes and tests. No live deployment.

## Implementing agent — read these first

1. `docs/architecture/durable_task_readiness.md` — evidence limits and adversarial cases
2. `rustd/crates/daemon/afd_fleet/src/durable_task/report/evidence.rs` — settlement boundary
3. `rustd/crates/daemon/afd_approval/src/inbox/resolve/stood.rs` — transactional resolution
4. `rustd/crates/runner/afr_supervisor/src/recovery/links.rs` — link containment
5. `ui/packages/app/lib/turns/turn-summary.ts` — history captions

## Files Changed (blast radius)

| File | Action | Why |
|---|---|---|
| `./VERSION` | EDIT | Release metadata |
| `cli/package.json` | EDIT | CLI release metadata |
| `cli/src/lib/state-lock.ts` | EDIT | Respect a live process holding a file lock |
| `cli/test/state-lock.unit.test.ts` | EDIT | Compete with a slow process in an empty directory |
| `cli/test/state.unit.test.ts` | EDIT | Inject failure on the atomic guard link |
| `rustd/Cargo.toml` | EDIT | Rust release metadata |
| `rustd/Cargo.lock` | EDIT | Rust package versions |
| `docs/architecture/README.md` | EDIT | Architecture index |
| `docs/architecture/durable_task_readiness.md` | EDIT | Audit and decisions |
| `docs/architecture/durable_tasks.md` | EDIT | Execution and stop policy |
| `docs/architecture/checkpoints.md` | EDIT | Link handling |
| `docs/architecture/config_reference.md` | EDIT | Progress rules |
| `docs/architecture/data_model.html` | EDIT | Schema authority and foreign key audit |
| `rustd/crates/runner/afr_supervisor/src/recovery/{catalog/scan,catalog/mod,files,links,source/mod,catalog_read_tests,tests/restore/success}.rs` | EDIT | Safe guest links and graph tests |
| `rustd/crates/daemon/afd_approval/src/inbox/resolve/{mod,stood}.rs` | EDIT | Single transaction for answer admission |
| `rustd/crates/daemon/afd_approval/src/restriction.rs` | EDIT | Access restoration |
| `rustd/crates/daemon/afd_approval/src/{sql,error}/mod.rs` | EDIT | Describe locks and errors |
| `rustd/crates/daemon/afd_approval/{src/error/raise,tests/error_surface}.rs` | EDIT | Reject mismatched answer replays |
| `rustd/.config/nextest.toml` | EDIT | Isolate the answer contention test |
| `rustd/crates/daemon/afd_approval/src/sql/{lock_gate_fleet_thread,lock_fleet_thread,resolve_gate}.sql` | EDIT | Acquire the correct lock |
| `rustd/crates/daemon/afd_turns/src/{lib,stage/mod}.rs` | EDIT | Stage the accessible successor |
| `rustd/crates/daemon/afd_turns/src/{sql/select_backlog.sql,backlog.rs}` | EDIT | Account for held answers |
| `rustd/crates/daemon/afd_fleet/src/run/sql/apply_report_notice.sql` | EDIT | Delay wake until sibling questions resolve |
| `rustd/crates/daemon/afd_approval/tests/test_integration_{inbox_continuation,access_restrictions}.rs` | EDIT | Crash and duplicate answer cases |
| `rustd/crates/daemon/afd_approval/tests/support/gate_lane.rs` | EDIT | Share refusal fixtures |
| `ui/packages/app/components/domain/turns/{TurnsList,TurnDetailsDialog}.tsx` | EDIT | Show historical question state |
| `ui/packages/app/components/domain/conversation/thread/useFleetThreadEntries*` | EDIT | Render answered entries with scope |
| `ui/packages/app/lib/turns/turn-{gate-state,summary}*.ts` | EDIT | Project historical answers and test identity |
| `ui/packages/app/lib/streaming/fleet-stream-row.ts` | EDIT | Preserve the native answer link |
| `ui/packages/app/lib/turns/turn-payload.ts` | EDIT | Describe the historic question receipt |
| `ui/packages/app/tests/fleet-thread/schedule-activity.test.ts` | EDIT | Test the historic receipt |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/` | EDIT | Exercise goal replies |
| `ui/packages/app/tests/{turn-details-dialog,turns-list}.test.tsx` | EDIT | Test the displayed answer state |
| `rustd/crates/daemon/afd_db/schema/20270102050000_fleet_task_assessments.sql` | CREATE | Store evidence references per accepted outcome |
| `rustd/crates/daemon/afd_db/src/migration.rs` | EDIT | Register the additive migration |
| `rustd/crates/daemon/afd_db/tests/` | EDIT | Validate migrations |
| `rustd/crates/daemon/afd_fleet/src/durable_task/report/` | EDIT | Guard last save and record evidence |
| `rustd/crates/daemon/afd_fleet/src/durable_task/waits/` | EDIT | Fence delayed observations to their original wait |
| `rustd/crates/daemon/afd_fleet/src/durable_task/decision/{authorize.rs,previous_goal.sql}` | EDIT | Retain the assessed call on escalation |
| `rustd/crates/daemon/afd_fleet/src/durable_task/github/{status,status_tests,status_fixtures,status_contexts,status_completion_tests}.rs` | EDIT | Check pull request status observations |
| `rustd/crates/daemon/afd_fleet/src/durable_task/accept/` | EDIT | Check objective acceptance |
| `rustd/crates/daemon/afd_fleet/tests/test_integration_durable_tasks/` | EDIT | Test checkpoint, decision and concurrent task settlement |
| `rustd/crates/e2e/af_e2e/tests/test_integration_rust_runner_durable_tasks/failing_pr.rs` | EDIT | Verify both GitHub APIs through the runner |
| `rustd/crates/daemon/afd_api/tests/runner_plane/test_integration_durable_task_routes/fixture.rs` | EDIT | Remove owned assessment history before the fixture deletes the parent decision |
| `rustd/crates/protocol/af_wire/src/decision/{goal,answer,mod}.rs` | EDIT | Represent the repeated unmet stop cause |
| `rustd/crates/runner/afr_agent/src/loop/durable_task*.rs` | EDIT | Retain evidence and request missing proof |
| `rustd/crates/runner/afr_agent/src/decision/goal.rs` | EDIT | Keep assessed statement evidence |
| `rustd/crates/runner/afr_agent/tests/` | EDIT | Test unmet goal recovery |
| `rustd/crates/runner/afr_tools/src/verbs/tasks/` | EDIT | Require observable completion tests |
| `rustd/crates/runner/afr_tools/tests/` | EDIT | Exercise the task tool |
| `rustd/crates/runner/afr_supervisor/src/run_loop/recovery.rs` | EDIT | Check final save report handoff |
| `docs/v2/active/M275_001_P1_API_DOCS_UI_VERIFY_DURABLE_TASK_OUTCOMES.md` | CREATE | Record and close the reviewed plan |
| `.agents/skills/aft-readiness/SKILL.md` | EDIT | Tie tracks to the user journeys |
| `.agents/skills/aft-readiness/durable-tasks.md` | NEW | Exercise interrupted work, review and recovery in hosted dev |
| `playbooks/operations/github_app_registration/001_playbook.md` | EDIT | Verify permission acceptance before rollout |
| `docs/architecture/apps.md` | EDIT | Document the GitHub access boundary |
| `rustd/crates/daemon/afd_fleet/src/test_util/github/exchange.rs` | EDIT | Assert that the broker asks for granted statuses |
| `rustd/crates/daemon/afd_fleet/src/durable_task/github/status_completion_tests.rs` | EDIT | Refuse incomplete reads |
| `tests/fixtures/fleets/hitl/tracks.json` | EDIT | Match real user requests to the fixture fleets |
| `docs/human_app.html` | EDIT | Synchronize the existing walkthroughs with their source |
| `rustd/crates/daemon/afd_fleet/src/run/decision.rs` | EDIT | Set the approved cutoff once at issue |
| `rustd/crates/daemon/afd_fleet/tests/test_integration_run_gates/decision.rs` | EDIT | Check high and low catalogue settings on the wire and in storage |
| `rustd/crates/protocol/af_wire/tests/goal_next.rs` | EDIT | Check the exact cutoff and just below |
| `deploy/local/bootstrap-decision.ts` | EDIT | Keep the acceptance profile consistent |
| `deploy/local/bootstrap-secrets.test.ts` | EDIT | Pin the local seed and revision |

## Applicable Rules

- **tests.md** — TEST-REDGREEN, TEST-OUTCOME, TCF
- **domains/architecture.md** — ARCH-LAND, ARCH-GROUND
- **domains/sql.md** — SCH, MIG, SQL-SLOT, SGR, SQL-IMMUTABLE, SQL-READER, SQL-PREPARE, CNX, TXN
- **docs.md** — DOC-S6, DOC-02

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|---|---|---|
| orly gate work | yes | Keep all edits scoped |
| orly gate pr | yes | Run repository checks with an independent review |
| File and function length | yes | Put independent helpers in their owning modules |

## Prior-Art / Reference Implementations

- **Reference:** `rustd/crates/daemon/afd_fleet/src/durable_task/report/checkpoint.sql` checks the reported save against the run and its cursors.
- **Reference:** `rustd/crates/daemon/afd_turns/src/stage/mod.rs` stages work on the caller's transaction.

## Sections (implementation slices)

### §1 — Preserve one continuation

- **Dimension 1.1** — Deliver an answer once across replay and rollback → Test `answer_is_atomic_with_continuation` (integration).
- **Dimension 1.2** — Distinguish pending from history → Test `links answers to their exact waiting turn` (unit).

### §2 — Restore safe workspace links

- **Dimension 2.1** — Capture guest links → Test `workspace_links_survive_restore` (unit).

- **Dimension 2.2** — Refuse an escape before allocation → Test `capture_refuses_foreign_and_escaping_links_before_allocating_a_plan` (unit).
- **Dimension 2.3** — Reject a cycle through an inherited link → Test `a_link_cannot_escape_or_cycle_through_a_retained_target` (unit).

### §3 — Bind the outcome to the evidence

- **Dimension 3.1** — Reject stale proof → Test `completion_rejects_a_replaced_save` (integration).
- **Dimension 3.2** — One group cannot authorize a stop. Two matching groups retain the last paid decision as `goal_no_progress` → Test `a_no_progress_stop_needs_two_matching_assessments` (integration).
- **Dimension 3.3** — Require an observable criterion → Test `rejects_circular_completion_statements` (unit).
- **Dimension 3.4** — Repeat identical misses and retain the final receipt → Test `repeated_identical_unmet_checks_escalate_with_the_last_decision_receipt` (unit).

### §4 — Follow up on the private repository review and readiness cases

- **Dimension 4.1** — Block completion after denied status access → Test `completion_reads_every_legacy_context_before_accepting_green` (unit).
- **Dimension 4.2** — Describe each user outcome and the evidence needed → Review the hosted cases against the independent audit.

- **Dimension 4.3** — Show the same user requests in the drill and readiness cases → Test `live verification brief` (browser).

- **Dimension 4.4** — Apply the same 80 percent threshold to all new runs → Test `issued_selection_survives_edits_revocation_and_catalogue_removal` (integration).

## Interfaces

Preserve wire shapes. Store only the identities needed to reconstruct the assessment.
Each operation checks the same task, run and current version before writing.

## Failure Modes

| Mode | Kind | Cause | Handling | Test |
|---|---|---|---|---|
| Lost answer | failure | Admission failed | Roll back the resolution | `answer_is_atomic_with_continuation` |
| Link escape | security | Malformed link | Reject before upload | `capture_refuses_foreign_and_escaping_links_before_allocating_a_plan`, `a_link_cannot_escape_or_cycle_through_a_retained_target` |
| Stale proof | failure | The saved version moved | Refuse completion | `completion_rejects_a_replaced_save` |
| Repeated question | failure | A history row has no proof | Show neutral history | `links answers to their exact waiting turn` |

## Invariants

1. A denied request confers no authority.
2. A saved link cannot escape the guest workspace.
3. A stale report cannot replace the current decision.

## Metrics & Observability

Keep task, decision and checkpoint identities together under the task boundary.
Keep private evidence, answers and user paths out of telemetry.

`continuation_wake_failed` carries only `error_code`. Drop the wake after commit and verify that polling recovers the same continuation.
Check `dt_transition` reasons `goal_no_progress`, `validation_failed`, `validation_missing`, `validation_pending` in decision and report tests.

## Acceptance Rubric (single scoring surface)

| # | Criterion | Verify | Expected | Priority | Graded |
|---|---|---|---|---|---|
| R1 | Safe recovery and current settlement | `make test-integration` | exit 0 | P0 | |
| R2 | Runner and history tests | `make test-unit` | exit 0 | P0 | |
| S1 | Source and format | `make lint-all` | exit 0 | P0 | |
| S2 | Synchronized version | `make check-version` | exit 0 | P0 | |
| S3 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

### Behaviour evals

**Answer replay through the dashboard.** Start a task on a served daemon and PostgreSQL. Answer “use alpha” on the pending card, then replay that action through the API.

Check the same answer receipt, exactly one continuation in storage, the original row marked “Answered” on reload and no pending card for the same question.
Repeat a file task, a denied gate, a duplicate answer and a missing proof in a dedicated hosted soak after deployment.

## Dead Code Sweep

Check the former split answer path, the history-only amber caption and any removed helpers.

## Out of Scope

No deployment or new model vendor. No reset of active tasks or checkpoint history.

## Product Clarity (authoring record)

1. **Successful user moment** — Read saved work and answer a question once.
2. **Preserved user behaviour** — Existing task controls still work.
3. **Optimal-way check** — Verify before settling.
4. **Rebuild-vs-iterate** — Keep task identities and tighten ownership.
5. **What we build** — Scoped decisions, transactional delivery, link recovery and truthful history.
6. **What we do NOT build** — A second scheduler.
7. **Fit with existing features** — Preserve tenant separation and replay.
8. **Surface order** — Shared daemon followed by the browser.
9. **Dashboard restraint** — Only a current pending decision requests attention.
10. **Confused-user next step** — Review unmet evidence and steer the task.

## Decomposition & alternatives (patch vs refactor)

The owner chose targeted changes over a replacement. The current task and turn owners already hold the required locks.

## Discovery (consult log)

> Yes, implement the targeted fixes with schema changes and regression tests in this PR.

The owner requested one PR. The approved audit carries the option comparison and counterexamples.

> Ensure the CI is resolved with greptile resolved.

> re read and align to the user journey in a realistic level.

Exercise a candidate 0.80 score alongside 0.95. Keep shared policy and live access unchanged.
Correct the queue wake explanation and require effective GitHub permission checks before rollout.

> The user journeys are in the @tests/fixtures/fleets too so read them on what we have built. Make it more realistic on how an end user will use.

Keep the four fleet identities and technical controls. Update the existing human journeys and their embedded copy.

> I want 0.8 or 80% check across every where. It can affect allt eh users.

This supersedes the earlier comparison-only plan. Set 8,000 basis points for every new assignment.
Keep previous decisions on their original snapshot. Leave live infrastructure alone.
