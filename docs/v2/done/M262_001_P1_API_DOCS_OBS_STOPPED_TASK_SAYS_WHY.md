<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M262_001: A task the goal check stops says why

**Prototype:** v2.0.0

**Milestone:** M262

**Workstream:** 001

**Date:** Dec 04, 2026

**Status:** DONE

**Priority:** P1, a task bound to a failing pull request ran five times on dev, and every run ended blocked with the same generic reply and no commit

**Categories:** API, DOCS, OBS

**Batch:** B1, stands alone

**Depends on:** M258_002 (done), whose Dimension 5.7 live run found this; M261_001 (done), which lets any repository bind an existing-pull-request task

**Provenance:** LLM-drafted (claude-opus-5-5, Dec 04, 2026), from the M258_002 Dimension 5.7 live run on dev, Dec 03, 2026; revised after an Elephant-Goldfish Model (EGM) review

**Canonical architecture:** `docs/architecture/durable_tasks.md` §How a task runs (the next-action table), §Goal evaluation and §Publishing to a pull request

---

## Overview

**Goal (testable):** A task whose goal check answers `BLOCKED`, or a `CONTINUE` or `WAIT` that misses its threshold at the end of a run, ends `blocked` with a reply naming that cause.

**Problem:** On Dec 03, 2026 a task bound to pull request (PR) `agentsfleet/linkwarden#11` ran five times across two runners. Its saves and the restore on the other runner worked: runner A restored runner B's save, 909 objects, in 46.6 s, with run 1's untracked files in place. Every run ended `blocked`, and the person read the same text each time: "Work is blocked because its completion or recovery evidence could not be verified." The runner journals show three causes.

1. **Judged stops look like internal errors.** The goal check runs after every action group, not only at the end of a run (`afr_agent/src/loop/durable_task.rs`, `after_group`). One check answered `BLOCKED` at confidence 0.95. Four answered `CONTINUE` below the profile's `continue_action` threshold (probability 0.80, confidence 0.70). `afr_agent/src/decision/goal.rs` turns both into `unavailable()` (`UZ-INTERNAL-003`), so the runner sends no goal report and the daemon settles `completion_unverified`.
2. **One unsure check ends the run.** Run 2 passed three checks (confidence 0.87, 0.91, 0.87), then stopped when its fourth fell to probability 0.78. That run's slice was already authorised.
3. **No run published.** No run called `propose_change`, the tool through which the daemon commits to the bound PR. Run 1's model tried `git push` and was refused. `propose_change` has no tool-guidance line, and nothing logs whether a run was offered it.

Today the runner sends `Blocked` only when a save fails (`afr_supervisor/src/run_loop/recovery.rs`, `capture_unavailable`). That path clears `decision_call_id` and writes its own reply.

**Solution summary:** The runner reports a judged stop as `Blocked` and keeps the goal call's `decision_call_id`. The daemon checks that stop against the recorded answer and names the cause in the settle reason. The reply text comes from the runner, as the save-failure path's does. Cause 2 is a design choice for the owner (§3). `propose_change` gains a guidance line, and the runner logs whether a run was offered it (§4).

**Design flow:**

```
action group ends ─► goal check ─► recorded answer
  every statement holds ............................ Complete ─► done                     (unchanged)
  CONTINUE/WAIT clears its threshold ............... Continue / Waiting                   (unchanged)
  BLOCKED, or DONE with a statement unmet .......... Blocked + call id  ─► cause "goal_blocked"
  finite CONTINUE/WAIT that misses its threshold ... Blocked + call id  ─► cause "goal_uncertain"
                                                     (§3: mid-run, may keep working instead)
  unknown choice, missing or non-finite number ..... unavailable() ─► completion_unverified (unchanged)

daemon, report preparation (decision/authorize.rs):
  Blocked + call id ─► load the recorded call ─► classify with the same rule
     ├─ matches ─► settle blocked, reason = cause, reply = the runner's text
     └─ record shows held statements or a passing action ─► refused ─► completion_unverified
  Blocked, no call id (save failure) ─► prerequisite_unavailable                          (unchanged)
```

## PR Intent & comprehension handshake

- **PR title (eventual):** fix(tasks): say why the goal check stopped a task
- **Intent (one sentence):** A person whose task stops reads why, and what to do next, instead of an internal error.
- **Authoring handshake:** The request: turn the 5.7 failure into a spec a fresh session can build, with no patch on `main` during the drill. ASSUMPTIONS I'M MAKING: 1. The thresholds stay as the decision profile sets them. 2. A judged stop at the end of a run still ends the task `blocked` and never starts another attempt. 3. The cause is derived from the recorded call, so the wire gains no field. 4. `propose_change` stays the only publishing path. 5. The shape and §3 still wait on the owner (Discovery).
- **Implementer handshake:** recorded in the PR Session Notes at PLAN, before any edit (SPEC-HANDSHAKE).

## Implementing agent — read these first

1. `rustd/crates/runner/afr_agent/src/decision/goal.rs` — where answers become `unavailable()` today.
2. `rustd/crates/runner/afr_agent/src/loop/durable_task.rs` — `after_group` and `assess_durable_task`: when the check runs, and the reply each disposition gets.
3. `rustd/crates/daemon/afd_fleet/src/durable_task/decision/authorize.rs` and `rustd/crates/daemon/afd_fleet/src/durable_task/report/{prepare,settle}.rs` — the daemon's check at preparation, and the settle that commits it.
4. `rustd/crates/runner/afr_supervisor/src/run_loop/recovery.rs` — `capture_unavailable`, the existing `Blocked` writer whose reply mechanism §1 mirrors.
5. `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/behavior/goal_results.rs` — the runner's goal tests, several of which §1 changes.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/pending/M262_001_P1_API_DOCS_OBS_STOPPED_TASK_SAYS_WHY.md` | EDIT, then move through `active/` to `done/` | this spec |
| `rustd/crates/protocol/af_wire/src/decision/goal.rs`, `rustd/crates/protocol/af_wire/src/decision/mod.rs` | CREATE, EDIT | `goal_next` and `GoalStop`: the one rule runner and daemon read a goal check's answers by |
| `rustd/crates/protocol/af_wire/tests/goal_next.rs`, `rustd/crates/protocol/af_wire/tests/wire_suite.rs` | CREATE, EDIT | the shared rule's own cases |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_evidence.rs` | EDIT | the stop's cause travels with its report |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/behavior/publication_offer.rs`, `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/behavior/mod.rs` | CREATE, EDIT | Dimensions 4.1 and 4.2; `publication.rs` is 337 lines |
| `rustd/crates/daemon/afd_fleet/src/durable_task/report/mod.rs` | EDIT | `PreparedReport` carries the stop, and the settlement exposes it for the outcome label |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/goal_stops.rs`, `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/goal_evidence.rs`, `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/mod.rs` | CREATE, EDIT | Dimensions 2.1 to 2.4, over `goal_evidence.rs`'s shared helpers |
| `rustd/crates/protocol/af_observability/src/metrics/census.tsv` | EDIT | the task operation families' ceiling, 21 operations × 12 outcomes = 252 |
| `rustd/crates/runner/afr_agent/src/decision/goal.rs` | EDIT | judged stops become `Blocked` with the call id; the next-action mapping moves into its own function, since `assess` is already 87 lines; `Judged` carries the check's `GoalNext`, so a stop always has its cause |
| `rustd/crates/runner/afr_agent/src/loop/durable_task.rs` | EDIT | the reply for each cause; §3's mid-run rule; a slice's own prompt to the model is the check's evidence, never the person's reply |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/behavior/goal_results.rs` | EDIT | `untrusted_goal_results_authorize_no_report`'s low-confidence `WAIT` and `DONE` cases become `Blocked`, and its `ESCALATE` case stays unavailable; Dimensions 1.1 to 1.4 |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/behavior/replies.rs`, `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/behavior/goal_fixture.rs` | EDIT, CREATE | Dimension 1.5, over the goal-check fixtures moved out of `goal_results.rs` |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/behavior/tool_evidence.rs` | EDIT | its `DONE` with an unmet statement is now a judged stop, not an unavailable check |
| `rustd/crates/runner/afr_agent/src/loop/publication/mod.rs` | EDIT | `propose_change`'s guidance line, through `Describe::guidance` |
| `rustd/crates/runner/afr_agent/src/loop/construction.rs` | EDIT | logs `task_publication_offered` |
| `rustd/crates/daemon/afd_fleet/src/durable_task/decision/authorize.rs`, `rustd/crates/daemon/afd_fleet/src/durable_task/decision/compile.rs` | EDIT | authorizes every disposition by §1's rule, so its own threshold copy (`choice`) goes; the next-action question is built from `NEXT_ACTION` |
| `rustd/crates/daemon/afd_fleet/src/durable_task/report/prepare.rs`, `rustd/crates/daemon/afd_fleet/src/durable_task/report/settle.rs` | EDIT | the cause travels to settle for the `dt_transition` reason, mapped in `settle.rs`; `prepare`'s continuation and settle's disposition match move into their own functions, under the 50-line cap |
| `rustd/crates/daemon/afd_fleet/src/durable_task/mod.rs`, `rustd/crates/protocol/af_observability/src/metrics/label/durable_task.rs` | EDIT | a judged block counts as its own outcome, not `Unavailable` |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/**` | CREATE, EDIT | Dimensions 2.1 to 2.4; the wait suite's and `goal_evidence.rs`'s `WAIT` and `CONTINUE` records leave a statement unmet, as a runner's do |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/task_inputs.rs` | EDIT | a person's reply wakes a blocked task, as the stop's reply asks |
| `rustd/crates/daemon/afd_api/tests/runner_plane/integration_durable_task_routes/goal_stop.rs`, `…/integration_durable_task_routes/mod.rs`, `…/integration_durable_task_routes/decisions.rs`, `…/integration_durable_task_routes/fixture.rs` | CREATE, EDIT | Dimension 2.5, over the suite's binding and goal-check helpers, with the native gateway on its router |
| `rustd/crates/daemon/afd_api/tests/harness/native/stores.rs` | EDIT | the test gateway's run service holds the task owner, as `main/src/plane/mod.rs` wires it; it held none, so a task report on the native lane was dropped |
| `docs/architecture/durable_tasks.md` | EDIT | the next-action table, §Goal evaluation's "refused as ambiguous" lines, the blocked-handoff line, and the replies |
| changelog entry in the `~/Projects/docs` repository | EDIT | a stopped task's reply changes; committed on that repository's own branch after merge |

## Applicable Rules

- **`languages/rust.md`** — ERR-RS, RS-MAPERR: `unavailable()` stays the error for a call that is unknown, superseded, refused or invalid, and for an unknown choice or a missing or non-finite number.
- **`domains/logging.md`** — LOG-EVENT, LOG-FIELDS: the new event carries ids, a boolean and fixed reason words.
- **`tests.md`** — TNM, TEST-NEG, TEST-INJECT, TEST-LANE.
- **`spec.md`** — SPEC-FRAME for the architecture page edit.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `make lint-all` | yes | Rust edits in five crates |
| `make test-unit`, `make test-integration` | yes | new runner, daemon and end-to-end tests |
| OpenAPI drift | no | `DurableTaskReport` is not in `public/openapi.json` |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes | `goal.rs` `assess` (87 lines) and `authorize::goal` (50) each get their new branch as a function of its own; `settle.rs` (319) stays under the cap by keeping the mapping in `prepare.rs` |

## Prior-Art / Reference Implementations

- **Reference:** `authorize.rs`'s existing check that a `Continue` or `Waiting` report clears its recorded call's threshold, and `recovery.rs`'s `capture_unavailable`, which sets the reply on the runner side. Mirror both. Divergence: none.

## Sections (implementation slices)

### §1 — The runner reports a judged stop as Blocked

When a statement falls short, one rule maps the answer, and runner and daemon share it, so a valid report is never refused as forged:

- `BLOCKED`, or `DONE` with a statement unmet, at any confidence → `Blocked`, cause `goal_blocked`. The policy has no `BLOCKED` threshold (`af_wire/src/decision/config.rs`), so the reply words it as the check's pick, not a verdict.
- A `CONTINUE` or `WAIT` whose confidence and probability are finite, missing either part of its threshold → `Blocked`, cause `goal_uncertain`.
- An unknown choice (such as `ESCALATE`), a missing confidence or probability, or a non-finite number → `unavailable()`, unchanged.

The report keeps `decision_call_id`. The reply is the model's own final answer when it gave one, followed by the cause sentence:

- `goal_blocked`: "The goal check judged this task blocked, or done while a statement is unmet. Tell the fleet what the task needs with `agentsfleet fleet steer`, or change what counts as done in the browser." The cause covers `DONE` with a statement unmet as well as `BLOCKED`, so it names no single pick.
- `goal_uncertain`: "The goal check was not sure what this task should do next, so it stopped. Tell the fleet how to go on with `agentsfleet fleet steer`."

- **Dimension 1.1** — `BLOCKED` reports a judged block → DONE — Test `a_blocked_answer_reports_blocked_with_its_call` (unit, `goal_results.rs`): statements unmet, `BLOCKED` at confidence 0.95 → `Blocked`, `decision_call_id` set, and no `task_goal_unavailable` event (`Capture`). False pass rejected: a `Blocked` with no call id.
- **Dimension 1.2** — an unsure `CONTINUE` reports an unsure block → DONE — Test `a_continue_missing_its_probability_reports_blocked_unsure` (unit): the fixture's `continue_action` overridden to probability 0.80 and confidence 0.70, and the answer `CONTINUE` at probability 0.78, confidence 0.71 → `Blocked`. False pass rejected: a confidence-only check, which passes at 0.71.
- **Dimension 1.3** — a clear `CONTINUE` is unchanged → DONE — Test `a_continue_clearing_its_threshold_still_continues` (unit): probability 0.93, confidence 0.91 → `Continue`. False pass rejected: every unmet answer turned into `Blocked`.
- **Dimension 1.4** — an unknown choice and a refused call stay internal failures → DONE — Test `an_unknown_choice_or_refused_call_is_still_unavailable` (unit): `ESCALATE`, and a recorded `Refused` → `UZ-INTERNAL-003`, no report. False pass rejected: `ESCALATE` read as `BLOCKED`.
- **Dimension 1.5** — the reply names the cause → DONE — Test `a_slice_ending_on_a_stop_replies_with_its_cause_alone` (unit, `replies.rs`): a slice that ends on a `BLOCKED` or an unsure `CONTINUE` replies with that cause alone; `a_blocked_answer_reports_blocked_with_its_call` keeps a non-empty answer with the cause after it. False pass rejected: the slice's own prompt to the model in the reply, or today's "The task is blocked; its current progress will be saved."

### §2 — The daemon checks the cause against the record

At report preparation, `authorize::goal` handles a `Blocked` that carries a `decision_call_id`. It loads the recorded call, as it already does for `Continue`, and classifies its answer with §1's rule. A match is accepted, and the cause travels in `PreparedReport` to settle, which logs it as the `dt_transition` reason. The report is refused, and the task settles `completion_unverified` as today, when the record shows held statements, a `CONTINUE` or `WAIT` clearing its threshold, or an answer §1 leaves unavailable. A `Blocked` with no call id keeps today's `prerequisite_unavailable`, so a failed save is unchanged. A judged block is counted as its own outcome, `Blocked`, not `Unavailable`. Today a `Blocked` is accepted unchecked (`authorize.rs`), and it only ever stops work. Every other disposition is authorized by the same rule, so a `Continue` or `Waiting` whose record holds every statement is refused: the runner reports that record as `Complete`.

- **Dimension 2.1** — a judged block settles with its reason → DONE — Test `a_goal_blocked_report_settles_blocked` (integration, live Postgres): a recorded `BLOCKED`, and a `DONE` with its statements unmet, each then a `Blocked` report naming it → task `blocked`, `dt_transition` reason `goal_blocked`, the runner's reply kept, no continuation written, one `report_commit` counted `blocked` and none `accepted`; and `a_blocked_report_naming_no_call_is_still_a_failed_save` settles the report `capture_unavailable` writes as `prerequisite_unavailable`. False pass rejected: reason `prerequisite_unavailable` for the first case.
- **Dimension 2.2** — an unsure block settles with its reason → DONE — Test `a_goal_uncertain_report_settles_blocked` (integration): a recorded `CONTINUE` and a recorded `WAIT`, each at probability 0.78 → reason `goal_uncertain`. False pass rejected: the same reason for every block.
- **Dimension 2.3** — a block the record contradicts is refused → DONE — Test `a_block_the_recorded_call_contradicts_is_refused` (integration): a recorded `CONTINUE` or `WAIT` at probability 0.93, or held statements, then a `Blocked` naming it → refused `UZ-DT-007`, and the task settles `completion_unverified`; a pick the question does not offer (`ESCALATE`) is refused `UZ-DT-002` before the rule reads it. False pass rejected: any `Blocked` accepted unchecked.
- **Dimension 2.4** — another run's call is refused → DONE — Test `a_block_naming_another_runs_call_is_refused` (integration): the `decision_call_id` of a different task's run → refused. False pass rejected: a lookup by id alone.
- **Dimension 2.5** — the real path → DONE — Test `a_task_whose_goal_check_picks_blocked_ends_blocked_with_its_cause` (integration, `afd_api` runner-plane durable-task suite): the run binds a task and records a `BLOCKED` goal answer over HTTP, then reports on a real native session's report lane; the task reads `blocked`, the transition reason is `goal_blocked`, and the turn keeps the runner's reply. False pass rejected: the `completion_unverified` text, and any `dt_report_evidence_refused` event. The live runner is R6's rerun of the 5.7 drill on dev.

### §3 — An unsure check partway through a run (owner decision)

The goal check runs after every action group (`durable_task.rs`, `after_group`). Today a `CONTINUE` that misses its threshold partway through ends a run whose slice was already authorised. **Owner ruling (Dec 04, 2026):** an unsure check asks the person. A mid-run `CONTINUE` or `WAIT` that misses its threshold ends the run with `goal_uncertain`, and its reply tells the person how to go on; the person's reply wakes the blocked task and queues its next attempt (`accept/input.rs`). The keep-working proposal is cut.

- **Dimension 3.1** — an unsure check partway through a run stops and asks the person → DONE — Test `an_unsure_check_mid_run_stops_and_asks_the_person` (unit, `goal_results.rs`): two action groups are scripted, and group 1's check answers `CONTINUE` at probability 0.78 → one check, one model call, a `Blocked` report, and a reply that tells the person how to go on. False pass rejected: a run that starts group 2.

### §4 — A run that may publish is told how, and says so

`Propose` gains a guidance line through `Describe::guidance`. The run's `## Tool guidance` lists it only when the tool is offered: "Changes reach the bound pull request only through `propose_change` with a validation command; `git push` is refused." At construction, when the run has a task, the root logs `task_publication_offered` with `durable_task_id`, `offered`, `target_kind` (`existing_pr` or `api_only`) and, when not offered, `withheld_by` (`no_shell` or `api_only`). A child loop holds no task, so it logs nothing.

- **Dimension 4.1** — the offer is logged → DONE — Test `a_task_run_logs_whether_it_offers_propose_change` (unit, `publication_offer.rs`): an `existing_pr` root with `shell` → `offered=true`; with neither `shell` nor `exec_command` → `offered=false`, `withheld_by=no_shell`; an `api_only` task → `withheld_by=api_only`; a run with no task → no event. False pass rejected: an `offered=false` with no reason.
- **Dimension 4.2** — a run offered the tool is told how → DONE — Test `a_run_offered_propose_change_is_told_it_is_the_only_way_to_publish` (unit, `publication_offer.rs`): the instructions' `## Tool guidance` names `propose_change` and `git push`; a run not offered the tool has neither line. False pass rejected: the line given to every run.

## Interfaces

No wire change. `DurableTaskReport` keeps its fields. A `Blocked` with a `decision_call_id` now means a goal stop, and the daemon derives its cause from the recorded call.

- Settle reasons, logged on `dt_transition`: `goal_blocked`, `goal_uncertain`, `prerequisite_unavailable`. They are not stored, so `GET` on the task still reads only `blocked`.
- New log event `task_publication_offered`: `durable_task_id`, `offered`, `target_kind`, `withheld_by`.
- Metric `DurableTaskOutcome` gains `Blocked`.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Judged block | failure | the check picks `BLOCKED` | task `blocked`, cause sentence in the reply | `a_goal_blocked_report_settles_blocked` |
| Unsure at a run's end | failure | `CONTINUE`/`WAIT` misses its threshold | task `blocked`, `goal_uncertain` sentence | `a_goal_uncertain_report_settles_blocked` |
| Contradicted block | failure | the record shows a passing action or held statements | refused; `completion_unverified` | `a_block_the_recorded_call_contradicts_is_refused` |
| Replayed call | failure | a `Blocked` names another run's call | refused | `a_block_naming_another_runs_call_is_refused` |
| Decision provider down | failure | call refused, invalid or unknown | `UZ-INTERNAL-003`, `completion_unverified` (unchanged) | `an_unknown_choice_or_refused_call_is_still_unavailable` |
| Save fails after a judged block | failure | `capture_unavailable` clears the call id | `prerequisite_unavailable`, the save-failure reply (unchanged) | `a_goal_blocked_report_settles_blocked` |
| `propose_change` called while not offered | failure | a model calls a withheld tool | `NotOffered`, logged at info | `a_task_run_logs_whether_it_offers_propose_change` |

## Invariants

1. A judged block settles only when its recorded call supports it. The authority is the immutable, accounted decision-call row. The check runs at report preparation (`prepare.rs` calling `authorize::goal`), and settle rechecks the call's profile at commit. A refused preparation gives settle nothing, which settles `completion_unverified`. Dimension 2.3 is the shortest counterexample.
2. A judged block queues nothing. `needs_continuation` (`prepare.rs`) is false for `Blocked`, so no continuation is written. Dimension 2.1 asserts it.

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `task_publication_offered` | operator | a task run's root loop is built | `durable_task_id`, `offered`, `target_kind`, `withheld_by` | ids, a boolean and fixed words | `a_task_run_logs_whether_it_offers_propose_change` |
| `dt_transition` `reason` (existing) | operator | a task settles | gains `goal_blocked`, `goal_uncertain` | fixed words | `a_goal_blocked_report_settles_blocked` |
| `DurableTaskOutcome` (existing) | operator | a report commits | gains `Blocked` | label only | `a_goal_blocked_report_settles_blocked` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | A judged stop reports `Blocked`, and the rest are unchanged (§1) | `make test-unit` | exit 0, with the five Dimension 1 tests among those passed | P0 | |
| R2 | The daemon checks the cause and refuses contradictions (§2) | `make test-integration` | exit 0, with Dimensions 2.1 to 2.4's four tests among those passed | P0 | |
| R3 | The real path ends blocked with its cause (§2) | `make test-integration` | `a_task_whose_goal_check_picks_blocked_ends_blocked_with_its_cause` passed | P0 | |
| R4 | §3 as the owner ruled | `make test-unit` | `an_unsure_check_mid_run_stops_and_asks_the_person` passed | P1 | |
| R5 | A run says whether it may publish, and is told how (§4) | `make test-unit` | both Dimension 4 tests passed | P1 | |
| R6 | The 5.7 drill reruns on dev (evidence, not a gate) | manual, recorded in the PR Session Notes | run ids, runners, checkpoint, both commit hashes and final state | P2 | ❌ dev, Dec 05, 2026: one publisher commit, `74b7e2ecc` from task `01a24751`; none from `01a23d6d` (Discovery, R6 rerun; its PR's Session Notes) |
| S1 | Lint green | `make lint-all` | exit 0 | P0 | |
| S2 | Unit green | `make test-unit` | exit 0 | P0 | |
| S3 | Integration green | `make test-integration` | exit 0 | P0 | |
| S4 | Version consistent | `make check-version` | exit 0 | P0 | |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

### Behaviour evals

- **Grounding rule:** the cause sentence names only the recorded answer's choice, never a check result or commit that does not exist.
- **Golden set:** the 5.7 drill's runs, re-scored after deploy, with R6's evidence as the set.
- **Ship threshold:** unmeasured. §4's guidance line is a nudge, and this spec does not promise that a run calls `propose_change`.
- **Fallback:** a run that never publishes still ends with a named cause.

## Dead Code Sweep

N/A: no files deleted.

## Out of Scope

- Moving the goal thresholds. Not planned; they are the decision profile owner's setting.
- Retrying an unsure check at a run's end. Not planned; it is an attempt no one authorised.
- Storing the settle reason on the task row. Not planned; the reply and the logs carry it.
- The flaky `afg_entry` tracker tests seen in the same session: M263_001.

---

## Product Clarity (authoring record)

1. **Successful user moment** — a person reads a stopped task's reply and knows whether the check picked `BLOCKED` or was unsure, and the command to send next.
2. **Preserved user behaviour** — tasks that clear their checks continue, wait and finish as today; save failures read as today.
3. **Optimal-way check** — the reply is the shortest path: the runner already writes it, and the daemon already holds the recorded answer.
4. **Rebuild-vs-iterate** — iterate; `Blocked` exists on the wire and in settle.
5. **What we build** — §1's rule in runner and daemon, two reply sentences, one outcome label, §3 as the owner ruled, one guidance line and one log event.
6. **What we do NOT build** — a new wire field (derived instead); threshold changes; a retry; a `git push` route.
7. **Fit with existing features** — builds on M261_001's binding; the `Continue` path keeps its thresholds, now read by the shared rule.
8. **Surface order** — API first; the command line and browser already show the reply.
9. **Dashboard restraint** — no new screen.
10. **Confused-user next step** — the reply names `agentsfleet fleet steer` and the browser's "What counts as done?" panel.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** runner (§1), daemon (§2), the mid-run choice (§3), publishing visibility (§4). §2 needs §1's reports; §3 and §4 are independent.
- **Alternatives considered:** (a) a `blocked_by` wire field, dropped because the daemon already holds the recorded answer, and the field would add 23 struct-literal sites and a forged-cause failure; (b) lowering `continue_action`, rejected as weakening a safety gate to pass one drill; (c) retrying an unsure check, rejected as unauthorised work; (d) a scripted, gating 5.7 drill in `af_e2e`, possible later, and kept here as non-gating evidence because the live drill depends on a real model.
- **Patch-vs-refactor verdict:** a **patch**, because each piece extends an existing arm or type.

## Discovery (consult log)

- **Consults** — Source revision `origin/main` `e61dc1d36`. The 5.7 run's evidence is on the authoring machine in `~/.cache/runner-b/evidence/`: `SUMMARY.md`, both runner journals, `task.json` and `turns.json`. Task `01a23d6d-d9ca-78b7-b2ef-77e49b49267d`; fleet `01a23d6c-f05f-70b3-b68b-cde5342da098`; PR `agentsfleet/linkwarden#11`, left open and unchanged. A first shape question went to the owner on Dec 04, 2026 and timed out.
- **Model reviews** — EGM review, claude-opus-5-5, Dec 04, 2026, first draft: 5 blockers, 16 should-fix, 13 nits. This revision applies them: it drops the `done` promise from the goal and makes the live drill non-gating; drops the wire field for a derived cause; corrects the second `Blocked` writer; pins one classification rule for runner and daemon; corrects the test homes and length gates; states the reply mechanism; adds the metric label; and uses "offered" in place of "hold". Not re-reviewed after this revision.
- **Open blockers** — none. The two questions put on Dec 04, 2026 timed out; the build proceeded on assumption 1 (thresholds stay), and the owner then ruled §3:

> Owner (Indy, Dec 04, 2026): "well i think we agreed to ask the user on this when you fail that i what should have happened?" — context: §3, an unsure goal check partway through a run. Read as: the run stops and asks the person, rather than keeping working; the `goal_uncertain` reply asks, and the person's reply wakes the task.
> Owner (Indy, Dec 04, 2026): "3 for three rerun on dev covering live runner" — context: Dimension 2.5's home. No `af_e2e` harness runs a task with a scripted goal check, so the real path is proven over HTTP in the `afd_api` runner-plane durable-task suite, and R6's rerun of the 5.7 drill on dev covers the live runner.

- **R6 rerun** — dev, Dec 05, 2026, 10:44–11:22 PM IST (17:14–17:52 UTC). Runner A `01a23cfa-45ca-777f-bc7a-1aec0c0f0961` (`zombie-dev-worker-ant`) ran `dev-d6388a9`, #895's merge tree `8730bac5`, the same tree as `3878295b4`. R6 grades ❌ because its Expected names both commits from the drill task.
  - **Restore across builds:** Task `01a23d6d`'s checkpoint `01a23d7a` was saved under `dev-3e82a2b`. Run `01a24733-2e3c` restored it at 10:45:25 PM IST (17:15:25 UTC): `checkpoint_restore_measured objects=912 acknowledged_bytes=52749660 total_ms=58859`. The run read `drill/run1-test-output.txt` and `drill/run1-digests.txt`, and found `CAUSE.md` untracked.
  - **Steer reached the task:** Steer turn `01a24733-0ffb` reached the blocked task through `task_input`.
  - **No publication from `01a23d6d`:** Run 7's last goal check was `CONTINUE` at probability 0.51, confidence 0.35 (`goal_uncertain`). Runs 8, 9 and 10 stopped at the goal check before their first model call: `BLOCKED` at 0.70/0.60, 0.59/0.45 and 0.76/0.68. Final state `blocked`, generation 20, 10 of 12 runs.
  - **Publisher commit:** Run 2 of a fresh task, `01a24751-4425-749d-a24f-c0ded5b4f75a`, called `propose_change`. Effect `01a24753-893d-7b86-8e30-5f1de936b79c` is `confirmed` as commit `74b7e2ecc` on `1858f773d`, by `agentsfleet-dev[bot]`, verified. It adds `CAUSE.md` and the `unescapeString.ts` fix; `title-regression`, the check that failed on `1858f773d`, passed on it (Actions run 47550105486).
  - **Fresh task's final state:** `blocked` after a `WAIT` at confidence 0.39, generation 4, 2 of 12 runs.
  - **Not proven live:** a failing check waking a task, since no task was `waiting` when a check finished; and two commits from one task.
  - **Defects seen, not fixed here:**
    - A resumed run's goal check before its first model call judges "Recovery reconciled; no new action has run." (`afr_agent/src/loop/durable_task.rs:70-74`). That check stopped 5 of 8 resumed runs before they acted on the person's message.
    - A task's first run read the chat's turns as its own and declined to start itself (`01a2474a`, `01a24751`).
    - `task_input` links the whole message, so a line meant for the chat reaches the task.
    - Of 15 steers, 5 never reached a task. The chat did the work or answered for the task three times, refused once, and once linked an older turn (`UZ-DT-003`).
    - A task blocked after publishing never hears its check.
  - **Disposition** (SPEC-SHIP, P2): the cause is the five defects above. The next step is the next spec, which takes all five with chat steering and subagents (quote below).
- **Deferrals and transfers** — none at close. After close, the five defects of the R6 rerun move to the next spec, beside chat steering and subagents.
  > Owner (Indy, Dec 05, 2026 11:56 PM IST (18:26 UTC)): "i want to preferrably take a fresh look and fix them in the new spec along with subagents" — context: the five defects above (R6 rerun).
- **Pre-merge review** — gstack `/review` (seven specialists and an adversarial pass) and `orly-standards-reviewer`, Dec 04, 2026, on `099667eb7`. Applied: the daemon authorizes every disposition by `goal_next`; a slice-end stop no longer shows the slice's prompt to the model as the reply; the `goal_blocked` reply no longer says "picked BLOCKED" when the check picked `DONE`; tests for the `blocked` outcome label, a blocked task's wake, `DONE` and unsure `WAIT` stops and the refusal cases; three functions split under the 50-line cap. The review's verdicts and the findings left as notes are in the PR's Review section.
- **Release** — Version 0.99.0, and shipped on PR #892's branch with M264_001's graded Dimensions, at the user's request on Dec 04, 2026:

> User (Dec 04, 2026): "well moe the version to 0.99 (if current version is 0.98)"
> User (Dec 04, 2026): "I prefer you push it in the same PR #892"
