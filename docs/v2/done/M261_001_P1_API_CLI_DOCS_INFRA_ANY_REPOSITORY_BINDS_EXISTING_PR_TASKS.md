<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M261_001: Any repository binds an existing-PR task with no workflow guard

**Prototype:** v2.0.0

**Milestone:** M261

**Workstream:** 001

**Date:** Nov 30, 2026

**Status:** DONE

**Priority:** P1, no repository the organisation owns can bind an existing-PR task today, so a fleet cannot fix a failing pull request anywhere

**Categories:** API, CLI, DOCS, INFRA

**Batch:** B1, stands alone

**Depends on:** M258_002, whose Dimension 5.7 end-to-end run found the refusal and reruns after this ships

**Provenance:** LLM-drafted (claude-opus-5-5, Nov 30, 2026), from Indy's decisions in the M258_002 Dimension 5.7 run

**Canonical architecture:** `docs/architecture/durable_tasks.md` §Publishing to a pull request and §How a task runs; `docs/architecture/runner_fleet.md` §Runner status

---

## Overview

**Goal (testable):** An open same-repository pull request in a repository with any workflows binds a task, takes the fleet's pushes, and ends done when the task's own completion statements hold, with no check gate in the daemon.

**Problem:** A fleet asked to fix a failing pull request is refused at `task_start` with `InvalidTarget` in every repository the organisation owns. The daemon demands that GitHub's whole workflow list equal a static list of approved files pinned by sha256, and that each file pass five shape rules (`workflow.rs:51`, `:104`, `:134-176`). Measured on Nov 30, 2026: `agentsfleet/linkwarden` passes 1 of 8 files, `orly` 1 of 4, `docs` 0 of 2, `cache-kit.rs` 0 of 4, `posthog-zig` 0 of 2, and `agentsfleet` lists 26 workflows against a cap of 16 approved. The same run found three runner faults: an operator cordon or drain has no way back (the admin actions are `cordon`, `drain`, `revoke`, `rotate`, `self_test`; `runner_fleet.md:152`), so the only undo was a database edit; a cordoned runner's process exits on the refused token and systemd restarts it every ~6 s (127 restarts in 13 minutes on Nov 30, 2026); and `fleet steer` waits silently when no runner can take the turn (the POST answered 200 in 324 ms, then no output). Separately, the `agentsfleet-dev` GitHub App subscribes to `pull_request` only and holds no Actions, Checks or Workflows permission, so no failing check can wake a waiting task.

**Solution summary:** The grant stops carrying workflows. Binding checks only the pull request and its head branch. The write token gains `workflows: write`, so nothing refuses a push for touching a workflow file. The daemon stops gating completion on GitHub checks: a task is done when its completion statements hold, and the model, which writes those statements from the person's words, reads whatever checks the person asked for (Actions, Vercel, Greptile) with its own tools. The GitHub App declares the permissions the model's reads need and the events that wake a waiting task. An operator lifts a cordon or drain with `uncordon` and `undrain`; a refused runner waits instead of exiting; `fleet steer` says when no runner can take the turn. The user-visible outcome: a fleet with write access to a repository can take any of its open same-repository pull requests and push fixes until the checks pass.

**Design flow:**
1. Person approves a GitHub grant: repositories, `access: write`, `base`, `publication: existing_pr`; no workflow field exists.
2. Fleet's model calls `task_start` with `{kind: existing_pr, repository, number}`; the daemon's `Github::prepare` reads the pull request and its head branch and binds or refuses on those reads alone.
3. Each push: `BoundPr::verify` rechecks the pull request is open and the head is the one the task last saw, then the publisher writes the commit with a token carrying contents, pull requests and workflows write.
4. GitHub runs whatever workflows that push starts; a finished `workflow_run` or `check_run` on the waited head wakes the task (unchanged, `waits/wake.rs`).
5. At the end of each attempt the decision model answers the task's statements; when every statement holds the task is done, with no daemon read of checks. A WAIT arms a wait on the head; the only native read left is `recheck`, which wakes the task when a check finished between the report and the arming commit, and gates nothing.

## PR Intent & comprehension handshake

- **PR title (eventual):** Let any repository bind existing-PR tasks; drop the workflow guard
- **Intent (one sentence):** A fleet can fix a failing pull request in any repository its owner granted write access to, without a hand-written list of workflow files.
- **Authoring handshake:** Indy wants a fleet with write access to a repository to take an open pull request in it, push fixes, and finish when its checks pass, with no static workflow names anywhere and no daemon or token guard on workflows. ASSUMPTIONS I'M MAKING: 1. The binding checks that do not concern workflows stay: open and unmerged, same repository, head not the default or a protected branch, head unchanged since the task last saw it. 2. "Checks pass" is whatever the person asked for, written by the model as a statement and read by the model; the daemon counts no checks. 3. Nothing stays backward compatible: the dev database is torn down at merge, so stored grants and targets carrying `workflows` are not migrated.
- **Implementer handshake:** recorded in the Pull Request Session Notes at PLAN, before any edit (SPEC-HANDSHAKE).

## Implementing agent — read these first

1. `rustd/crates/daemon/afd_fleet/src/durable_task/github/preflight.rs` — the binding and per-push checks; the workflow calls leave, everything else stays.
2. `rustd/crates/daemon/afd_fleet/src/durable_task/report/settle.rs` — `completed` and the WAIT settle, which stop reading checks; `report/mod.rs`'s `recheck` is the one read that stays, as a wake.
3. `rustd/crates/daemon/afd_credential/src/credential/github/request.rs` — the write reach and its "Never `workflows`" comment that this spec reverses.
4. `docs/v2/done/M236_001_P0_API_DOCS_INFRA_OBS_UI_GOAL_DRIVEN_DURABLE_REPAIR.md` §4 — the original requirement ("initially refuse … workflow edits"; "Review workflow/secret/environment eligibility") that this spec supersedes by owner decision.
5. `playbooks/operations/github_app_registration/001_playbook.md` — the App's documented events and permissions, which the dev App never matched.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `rustd/crates/protocol/af_fleet_runtime/src/config/raw/repository.rs` | EDIT | the grant scope loses `validation_workflows` and its list type |
| `rustd/crates/protocol/af_fleet_runtime/src/config/repository/mod.rs` | EDIT | the binding loses `ValidationWorkflow` and the reason that refused an existing-PR scope without workflows |
| `rustd/crates/protocol/af_fleet_runtime/src/config/mod.rs` | EDIT | stops re-exporting the removed type |
| `rustd/crates/protocol/af_fleet_runtime/src/config/repository/tests.rs` | EDIT | the existing-PR scope test asserts write and base only |
| `rustd/crates/daemon/afd_fleet/src/run/access/mod.rs` | EDIT | the access card's scope no longer reads or shows workflows |
| `rustd/crates/daemon/afd_fleet/src/durable_task/github/preflight.rs` | EDIT | binding and per-push checks drop the workflow review and the default-branch read |
| `rustd/crates/daemon/afd_fleet/src/durable_task/github/preflight_tests.rs` | EDIT | fixtures lose workflows; the new binding test lives here |
| `rustd/crates/daemon/afd_fleet/src/durable_task/github/types.rs` | EDIT | `BoundPr` loses its workflow list and `Workflow` is removed |
| `rustd/crates/daemon/afd_fleet/src/durable_task/github/mod.rs` | EDIT | stops re-exporting `Workflow` and declaring the `workflow` module |
| `rustd/crates/daemon/afd_fleet/src/durable_task/github/workflow.rs` | DELETE | the review, digest and shape rules |
| `rustd/crates/daemon/afd_fleet/src/durable_task/github/workflow_tests.rs` | DELETE | tests of the deleted rules |
| `rustd/crates/daemon/afd_fleet/src/durable_task/github/status.rs` | EDIT | `green` and the per-workflow list go; `checks_finished` over every run on the head stays for `recheck` |
| `rustd/crates/daemon/afd_fleet/src/durable_task/github/status_tests.rs` | EDIT | tests the finished read over all runs; green tests leave |
| `rustd/crates/daemon/afd_fleet/src/durable_task/report/settle.rs` | EDIT | done on held statements alone; WAIT arms with no check read |
| `rustd/crates/daemon/afd_fleet/src/durable_task/report/prepare.rs` | EDIT | the report reads no dependency status before settling |
| `rustd/crates/daemon/afd_fleet/src/durable_task/report/mod.rs` | EDIT | `recheck` remains the only check read, as a wake |
| `rustd/crates/daemon/afd_fleet/src/durable_task/row.rs` | EDIT | the stored target loses its workflows |
| `rustd/crates/protocol/af_wire/src/durable_task/target.rs` | EDIT | `ExistingPr` loses `workflows` |
| `rustd/crates/protocol/af_wire/src/durable_task/mod.rs` | EDIT | `DurableTaskWorkflow` is removed |
| `rustd/crates/protocol/af_wire/src/durable_task/dependency.rs` | EDIT | a check is one check run from any app: id, name, app, status, conclusion |
| `rustd/crates/protocol/af_wire/src/durable_task/effect.rs`, `rustd/crates/protocol/af_wire/tests/durable_task_validation.rs` | EDIT | a publication may change workflow files |
| `rustd/crates/daemon/afd_fleet/src/durable_task/decision/compile.rs` | EDIT | the pull-request decision prompt names the statements as the only completion checks |
| `rustd/crates/daemon/afd_fleet/src/durable_task/github/{tree_tests.rs}` | EDIT | fixtures lose workflows |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/{fixture.rs,github_authority.rs,github_server/exchange.rs,preflight/{mod.rs,remote.rs},publication_refusal.rs,publication_transport.rs,report_wait/{mod.rs,recheck.rs,support.rs}}` | EDIT | the live fixtures read no workflows, mint workflows write, and script check runs |
| `rustd/crates/daemon/afd_fleet/tests/integration_runner_admin.rs` | EDIT | §6 tests |
| `ui/packages/app/lib/api/tasks.ts`, `ui/packages/app/components/domain/tasks/{TaskNextStep,TaskRepositoryProgress,TaskPanel}.tsx` and their tests | EDIT | checks render by name and app; the target has no workflows |
| `cli/src/commands/fleet/{task-read,tasks}.ts`, `cli/test/{steer-repository.unit.test.ts,helpers-steered-work.ts,platform-runners.unit.test.ts}`, `cli/test/acceptance/{fixtures/command-matrix.ts,platform-operator-live.spec.ts}` | EDIT | the CLI reads the new check shape and runs `uncordon` and `undrain` |
| `ui/packages/app/tests/**` fixtures naming `workflows` | EDIT | fixtures lose the target's workflows |
| `public/openapi.json` | EDIT | regenerated with `--no-banner`; the target schema loses `workflows` |
| `rustd/crates/daemon/afd_credential/src/credential/github/request.rs` | EDIT | the write reach asks for `workflows: write` |
| `rustd/crates/daemon/afd_credential/src/credential/github/mod.rs` | EDIT | `GithubPermission` gains `Workflows` |
| `rustd/crates/daemon/afd_credential/src/credential/github/tests/request.rs` | EDIT | the write mint test names the workflows permission |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/github_authority.rs` | EDIT | the live binding fixture drops workflows; the §3 settle tests live here |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_gates/access_scopes.rs` | EDIT | the existing-PR write scope fixture drops workflows |
| `rustd/crates/daemon/afd_api_wire/src/admin/mod.rs` | EDIT | `RunnerAdminAction` gains `uncordon` and `undrain` |
| `rustd/crates/daemon/afd_runner/src/admin.rs`, `rustd/crates/daemon/afd_runner/src/sql/runner_admin/transition_runner_status.sql` | EDIT | the two transitions back to `active`, guarded by their from-states, and their history events |
| `rustd/crates/daemon/afd_api_operator/src/handler/operator/runner_patch.rs` | EDIT | routes the new actions |
| `rustd/crates/daemon/afd_runner/src/capacity/authority/{mod.rs,sql/acquire.sql,sql/check.sql,sql/prepare.sql}`, `rustd/crates/daemon/afd_runner/src/heartbeat/policy.rs`, `rustd/crates/daemon/afd_runner/src/sql/runner/select_runner_assigned_policy.sql` | EDIT | the authority reads return the status and refuse a cordon or drain as `Paused` |
| `rustd/crates/daemon/afd_gateway/src/error/{classify.rs,tests.rs}` | EDIT | `Paused` is answered retryable |
| `rustd/crates/daemon/afd_runner/tests/integration_runner_plane/connections/mod.rs` | EDIT | §7 tests |
| `rustd/crates/foundation/af_core/tests/{error_code.rs,problem/statuses.rs}` | EDIT | the new code's registry and status rows |
| `rustd/crates/foundation/af_core/src/error_code/**` | EDIT | the cordon or drain refusal code, its `REGISTRY` row and `problem/` entry |
| `cli/src/commands/platform/runners.ts`, `cli/src/commands/platform/runner-vocabulary.ts`, `cli/src/program/tree/platform-runners.command.ts` | EDIT | `uncordon` and `undrain` commands |
| `cli/src/commands/fleet/steer.ts`, `cli/test/fleet-steer-fold.integration.test.ts` | EDIT | the wait for a reply names its turn |
| `docs/architecture/runner_fleet.md` | EDIT | the new actions and the waiting refused runner |
| `playbooks/operations/runner_onboarding/001_playbook.md` | EDIT | a test runner runs on-demand, not spot |
| `rustd/crates/guest/afg_entry/Cargo.toml` | EDIT | `afg_agent` moves to the Linux-only table, where its one user `confine::inner` lives; an unused-dependency warning off Linux, approved by Indy on Nov 30, 2026 as outside this spec's own scope |
| `rustd/crates/daemon/afd_auth/src/{authenticate.rs,directory.rs,error.rs}`, `afd_auth/tests/{auth_error_taxonomy.rs,bearer_prefix_routing/resolution.rs}`, `rustd/crates/daemon/afd_state/src/{credentials/rows.rs,sql/mod.rs}`, `afd_state/tests/directory/runners.rs` | EDIT | §7: authentication answers a cordoned or drained runner `UZ-RUN-035` rather than `UZ-RUN-009`, so a reconnect retries (Greptile on #881; Indy: "there are two greptile fixes to solve too") |
| `.github/actions/toolbox-tools/action.yml` | EDIT | release downloads retry; the CDN refused CI runners with HTTP 618 on two runs; approved by Indy on Dec 1, 2026 ("fix this failure too") |
| `docs/architecture/durable_tasks.md` | EDIT | binding, publishing and completion describe the new rules and the accepted risk |
| `playbooks/operations/github_app_registration/001_playbook.md` | EDIT | the App also declares Workflows read and write and the Check run event |
| `docs/v2/done/M261_001_P1_API_CLI_DOCS_INFRA_ANY_REPOSITORY_BINDS_EXISTING_PR_TASKS.md` | CREATE | this spec, closed |
| `~/Projects/docs` changelog entry | EDIT | the public durable-task target shape changes; committed on the docs repository's own branch after merge |

## Applicable Rules

- **`tests.md`** — TEST-NEG, TEST-ERROR, TEST-DIFF, TEST-ABSENT: each removed refusal gets a test proving the former refusal now binds, and each kept refusal keeps its negative test.
- **`languages/rust.md`** — ERR-RS, RS-FROM: no new error kinds; removed variants leave no dead `From`.
- **`domains/http-surface.md`** — HTTP-OPENAPI, HTTP-BREAK: the target schema change is regenerated, and the break is allowed pre-launch with no alias.
- **`domains/auth.md`** — AUTH-GUARD: the write token's reach widens by one permission, named in the grant documentation.
- **`docs.md`** — DOC-S1: the architecture page states the accepted risk plainly.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `make lint-all` (clippy, shear, dead code) | yes — types and a module are deleted | remove every caller in the same commit; Dead Code Sweep rows prove it |
| OpenAPI drift check in `make test-unit` | yes — the target schema changes | regenerate `public/openapi.json` from `rustd/` with `--no-banner` |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | no — every touched file shrinks or stays under 220 lines | none needed |

## Prior-Art / Reference Implementations

- **Reference:** the event-draft publication mode in `preflight.rs`'s siblings, which binds a repository with no workflow review — mirror its absence of workflow reads.
- **Reference:** `playbooks/operations/github_app_registration/001_playbook.md` lines 33-34 — the documented App permission set this spec extends by Workflows write and the Check run event.

## Sections (implementation slices)

### §1 — The grant names a repository, access and base, and nothing about workflows

The GitHub grant's scope keeps `repositories`, `access`, `base` and `publication`, and loses `validation_workflows`. An existing-PR scope is valid with write access and a base. A scope that still sends `validation_workflows` is refused as an unknown key, because the scope type denies unknown fields. **Implementation default:** no alias or ignore-on-read, because nothing is backward compatible before the first production deploy.

- **Dimension 1.1** — DONE — an existing-PR write scope with a base and no workflows is accepted → Test `existing_pr_publication_needs_write_and_a_base` (unit): `{repositories:["acme/widgets"], access:"write", base:"main", publication:"existing_pr"}` parses; the same with `access:"read"` is refused.
- **Dimension 1.2** — DONE — a scope still naming `validation_workflows` is refused by its path → Test `a_scope_naming_validation_workflows_is_refused` (unit): the old shape returns the unknown-key error naming `validation_workflows`.

### §2 — Binding checks only the pull request and its head branch

`Github::prepare` keeps: the grant is existing-PR write on the repository with the PR's base; the person's message carries the exact PR link; the PR is open, unmerged, same-repository, its base equals the grant's base, its head is neither the base nor the default branch; the head branch is unprotected and its tip is the PR head; the head commit reads back. It drops `workflow::review` and `verify_default`. `BoundPr::verify`, run before every push, keeps the open, same-head and unprotected checks and drops the workflow re-verification. The state authority is GitHub's pull request and branch at read time; the guarded transition is the existing publication fence on `expectedHeadOid`, which refuses a head a person advanced.

- **Dimension 2.1** — DONE — a repository with workflows the old rules refused now binds → Test `a_repository_with_any_workflows_binds_an_open_pull_request` (integration): the scripted GitHub answers only the pull request, its branch and its head commit, in that order, and the task binds; any read of `actions/workflows` or `contents/.github/workflows` would find no scripted reply and fail the binding.
- **Dimension 2.2** — DONE — a merged pull request is still refused → Test `a_merged_pull_request_is_an_invalid_target` (unit): `state: closed, merged: true` returns `InvalidTarget` and writes nothing.
- **Dimension 2.3** — DONE — a head branch protected or moved since binding is still stale → Test `a_branch_protected_or_moved_since_binding_is_stale` (unit, existing): a protected branch or a tip differing from the bound head returns `StaleState` before any push.

### §3 — Done is the task's statements, and the daemon gates nothing on GitHub checks

A held-statement report ends a task done, bound pull request or not, and reads no check (`report/settle.rs`, `report/prepare.rs`): the statements are the task's completion checks, written by the model from the person's words, and when the person asks for checks to pass, including other apps' checks such as Vercel or Greptile, the model writes a statement for it and reads those checks with its tools. The decision prompt for a bound pull request says so and no longer adds "Required checks must finish successfully before completion" (`decision/compile.rs`). Only a WAIT reads the head, to arm its wait on what it shows: the head's check runs from every app (`GET /repos/{owner}/{repo}/commits/{sha}/check-runs?filter=latest`), each recorded with its name and app. If every one has already finished, the task continues at once, so no result is missed; otherwise it waits, and `report/mod.rs`'s `recheck` reads the head once more after the arming commit and wakes the task when every check run on it has finished. The wake's state authority is the task row's wait columns; the guarded transition is the existing fenced wait-to-ready update in `waits/wake.rs`.

- **Dimension 3.1** — DONE — held statements end a pull-request task done whatever its checks → Test `held_statements_end_a_bound_task_done_whatever_its_checks` (integration): a report with every statement held settles `done` with no wait armed, with or without a GitHub reader configured, and reads nothing from GitHub.
- **Dimension 3.2** — DONE — a check another app posted that finishes before the wait arms still wakes the task → Test `a_check_finished_before_arming_wakes_the_task` (integration): the report reads a running check, the post-arming read sees a finished check run posted by `vercel`, and the task moves to ready once with no wait left armed.

### §4 — The write token may change workflows, and the App can read and announce checks

The write reach asks for contents write, pull requests write and workflows write; read reaches are unchanged. The publication input's path rule no longer refuses `.github/workflows/…` (`af_wire/src/durable_task/effect.rs`); it still refuses `.git`, `.gitmodules`, `..` and empty segments. A write mint on an installation that lacks the workflows permission fails at the mint, naming it, rather than quietly narrowing. The `agentsfleet-dev` App declares Actions read, Checks read, Workflows read and write, and the Workflow run and Check run events, and Indy accepts them on installation 147781368. This is Indy's manual step; the agent verifies it with `gh api`.

- **Dimension 4.1** — DONE — the write mint asks for workflows write → Test `write_mint_asks_for_workflows_write` (unit): a write binding's request names `workflows: write` beside contents and pull requests.
- **Dimension 4.2** — DONE — an installation without the workflows permission fails the write mint → Test `write_reach_is_asked_for_where_the_installation_lacks_it` (unit, existing, extended): the request still names `workflows: write`, and the granted-narrower response is refused.
- **Dimension 4.4** — DONE — a publication may change a workflow file → Test `publication_accepts_workflow_paths` (unit): `.github/workflows/check.yml` and `.GiThUb/WORKFLOWS/check.yml` validate; `.git/config`, `.gitmodules` and `a/../b` are refused.
- **Dimension 4.3** — DONE — the dev App carries the permissions and events → Test `manual: dev App declaration` (manual): Indy saves the App settings and accepts them; evidence is `gh api apps/agentsfleet-dev` showing `actions: read`, `checks: read`, `workflows: write` and events `workflow_run`, `check_run`, pasted into Discovery.

### §5 — The architecture page says what changed and the run proves it live

`durable_tasks.md` states the binding rules, that the fleet's pushes may edit workflows and run the repository's workflows with its secrets, and that done is the task's statements with no check gate. The App playbook lists the extended permissions. `runner_onboarding/001_playbook.md` states that a test runner runs on-demand, since spot `m8i.2xlarge` was reclaimed twice in one hour on Nov 30, 2026, and `runner_fleet.md` documents `uncordon`, `undrain` and the waiting refused runner. The M258_002 Dimension 5.7 run reruns on `agentsfleet/linkwarden` unmodified.

- **Dimension 5.1** — the e2e rerun passes on the unmodified fork → Test `manual: M258_002 Dimension 5.7 rerun` (manual): Indy and the agent run the Dimension 5.7 prompt against a pull request into the fork's `dev` that fails the M224 title regression; evidence (run ids, runner names, checkpoint ids, head SHAs) lands in M258_002 Dimension 5.7.

### §6 — An operator can undo a cordon or a drain

The admin patch gains `uncordon` and `undrain` beside `cordon` and `drain`; each moves `runner.runners.status` back to `active` only from its own state (`cordoned`, or `draining` or `drained`), writes `runner_uncordoned` or `runner_undrained` to `runner.history`, and is a no-op on any other state. `revoke` stays one-way. The CLI gains `agentsfleet platform runners uncordon <RUNNER_ID>` and `undrain <RUNNER_ID>`. The state authority is the `status` column; the guarded transition is the existing conditional update in `afd_runner/src/admin.rs`'s `transition`, which commits before the response.

- **Dimension 6.1** — DONE — uncordon returns a cordoned runner to active and logs it → Test `uncordon_returns_a_cordoned_runner_to_active` (integration): cordon then uncordon leaves `status = active` and one `runner_uncordoned` history row.
- **Dimension 6.2** — DONE — uncordon touches nothing else → Test `uncordon_leaves_a_revoked_or_active_runner_unchanged` (integration): on `revoked` and on `active` it changes no row and writes no history.
- **Dimension 6.3** — DONE — the CLI command reaches the route → Test `platform_runners_uncordon_calls_the_admin_patch` (e2e): `cli/test/acceptance/platform-operator-live.spec.ts` runs the built CLI against a live daemon through `cordon`, `uncordon`, `drain`, `undrain` and `revoke`; `cli/test/platform-runners.unit.test.ts` proves each command sends its action.

### §7 — A refused runner waits instead of exiting

The daemon tells a paused host from a stopped one. The connection and heartbeat authority reads (`afd_runner/src/capacity/authority/{mod.rs,sql/*}`, `afd_runner/src/heartbeat/policy.rs` and its SQL) return the runner's status; a cordoned, draining or drained runner is refused as `Paused` with the new code `UZ-RUN-035` (`RUN_ADMIN_PAUSED`, 503), and a revoked or deleted one keeps `Revoked` with `UZ-RUN-009`. The gateway answers `Paused` as retryable and sends no `GoAway` (`afd_gateway/src/error/classify.rs`). The runner needs no change: a retryable refusal already makes its downlink reconnect, with a backoff built `without_max_times()` and clamped at 30 seconds (`afr_supervisor/src/downlink/reconnect.rs`), and runs reach it only over that stream, so a paused runner takes no work and keeps one process; the first accepted connection after `uncordon` or `undrain` resumes it. **Implementation default:** no runner-side pause state, because the existing reconnect loop already is one and adds no state that could stick.

- **Dimension 7.1** — DONE — a cordoned or drained runner is paused and resumes when lifted → Test `a_cordoned_runner_waits_and_resumes_on_uncordon` (integration): after `cordon` or `drain`, the connection check and a new opening are refused as `Paused` (`UZ-RUN-035`) and the host gets no work; after `uncordon` or `undrain` the same credential opens and gets work.
- **Dimension 7.2** — DONE — a revoked runner still stops → Test `a_revoked_runner_still_stops` (integration): revocation is refused as `Revoked` (`UZ-RUN-009`), and after deletion the credential is unknown.
- **Dimension 7.3** — DONE — the gateway tells the runner to retry only when paused → Test `a_paused_runner_retries_and_a_revoked_one_stops` (unit): `Paused` is retryable with reason `paused`; `Revoked` is not.

### §8 — `fleet steer` says what it is waiting for

After the daemon accepts a message, the CLI waits for the reply under a progress label naming the turn ("Waiting for a runner to answer turn …"), shown on a terminal in text mode and cleared before the reply prints (`cli/src/commands/fleet/steer.ts`). JSON output and scripts are unchanged. **Implementation default:** no daemon field reporting runner eligibility, because computing it outside the scheduler would duplicate its placement rules (status, liveness window, labels, ownership) and could disagree with them; the person sees what the turn waits for, and the turn runs when a runner can take it.

- **Dimension 8.1** — DONE — the wait names its turn → Test `steer_reports_a_queued_turn_when_no_runner_is_online` (unit): a started send waits under exactly one progress label, `Waiting for a runner to answer turn <TURN_ID>` (`cli/test/fleet-steer-fold.integration.test.ts`).
- **Dimension 8.2** — DONE — a turn queued while no runner can take it runs when one returns → Test `manual: Nov 30 runner outage` (manual): with runner A cordoned and runner B reclaimed, `stubborn-mule`'s messages accepted at 16:39:15, 16:43:36 and 16:44:28 UTC each answered HTTP 200 and stayed `received`; all three ran on A and read `processed` once A was restored at 16:52 UTC (`agentsfleet fleet turns 01a22d32-74c0-7983-848c-5611cabbf823`).

## Interfaces

The GitHub grant scope, as a fleet requests it and a grant stores it:

```json
{"repositories": ["agentsfleet/linkwarden"], "access": "write", "base": "dev", "publication": "existing_pr"}
```

The durable-task target `ExistingPr` keeps `repository`, `repository_id`, `number`, `branch`, `base`, `head`, `tree` and `url`, and loses `workflows`. The model-facing `task_start` target `{kind: "existing_pr", repository, number}` is unchanged.

`PATCH /v1/admin/runners/{runner_id}` accepts `{"action": "uncordon"}` and `{"action": "undrain"}`. A cordoned, draining or drained runner's connection is refused with `UZ-RUN-035` (retryable); a revoked one keeps `UZ-RUN-009`. A durable task's saved check is `{id, name, app, status, conclusion}`, one check run from any app. The CLI adds `agentsfleet platform runners uncordon <RUNNER_ID>` and `agentsfleet platform runners undrain <RUNNER_ID>`.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Merged or closed pull request | failure | `task_start` names a PR that is no longer open | `InvalidTarget`, nothing written; the model tells the person | `a_merged_pull_request_is_an_invalid_target` |
| Head moved by a person | race | someone pushed after the task read the head | `StaleState` before the push; the task re-reads the PR | `a_branch_protected_or_moved_since_binding_is_stale` |
| Statements held while checks fail | failure | the model judged done without reading the checks the person asked for | the task ends done; the person sees the failing checks on the pull request and steers with a new message | `held_statements_end_a_bound_task_done_whatever_its_checks` |
| Check finished before the wait armed | race | the delivery arrived while no wait existed | `recheck` reads the head once and wakes the task | `a_check_finished_before_arming_wakes_the_task` |
| Installation lacks workflows write | failure | the App or installation was not updated | the write mint fails naming the permission; no push | `write_reach_is_asked_for_where_the_installation_lacks_it` |
| Runner cordoned by an operator | failure | `cordon` while the runner holds a token | runner stays up, takes no runs, resumes on `uncordon` | `a_cordoned_runner_waits_and_resumes_on_uncordon` |
| Uncordon on a revoked runner | failure | operator runs `uncordon` after `revoke` | no change, no history row | `uncordon_leaves_a_revoked_or_active_runner_unchanged` |
| No runner online for a message | capacity | every eligible runner offline or cordoned | the CLI shows it waits for a runner to answer the named turn; the turn runs when a runner returns | `steer_reports_a_queued_turn_when_no_runner_is_online` |
| Fleet's push runs a secret-bearing workflow | security | the repository's own workflows load secrets on pull request pushes | accepted by the owner, no daemon response; recorded in the architecture page | `a_repository_with_any_workflows_binds_an_open_pull_request` |

## Invariants

1. A binding never reads a repository's workflow files — `Github::prepare` and `BoundPr::verify` call no `actions/workflows` or `contents/.github/workflows` path, asserted by the fake GitHub's request log in Dimension 2.1.
2. Every push is fenced on the head the task last saw — the publisher's `expectedHeadOid` refuses an advanced head (unchanged).
3. A write mint never narrows silently — `Granted::verify` refuses a response narrower than the request, which now includes `workflows: write`.
4. Completion never reads GitHub checks — `completed` takes no dependency status, so no check result can make or unmake done; Dimension 3.1 proves it.

## Metrics & Observability

N/A: no product or operator signal changes; the existing durable-task refusal and settle metrics carry the same labels.

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | Binding, completion and mint tests pass (§1-§4) | `make test-unit` | exit 0 | P0 || ✅ `make test-unit`: rustd 2603 + 257 + 3585 passed; app 3868 passed after `bun install`; cli 2237 passed |
| R2 | Live-Postgres binding and access tests pass (§1, §2) | `make test-integration` | exit 0 | P0 || ✅ `make test-integration`: 1713 passed (3 slow), exclusive 3 passed |
| R3 | No static workflow list survives (§1, §2) | `git grep -n -w -E "validation_workflows|ValidationWorkflow|DurableTaskWorkflow" -- rustd public ui` | only the §1 negative test that sends the old key | P0 || ✅ 2 matches, both the negative test `a_scope_naming_validation_workflows_is_refused`, which must send the old key |
| R4 | The workflow module is gone (§2) | `git ls-files rustd/crates/daemon/afd_fleet/src/durable_task/github/workflow.rs` | no output | P0 || ✅ no output |
| R5 | The dev App declares the permissions (§4) | `gh api apps/agentsfleet-dev --jq .permissions.workflows` | `write` | P0 || ✅ `write` |
| R6 | The dev App announces check results (§4) | `gh api apps/agentsfleet-dev --jq .events` | contains `workflow_run` and `check_run` | P0 || ✅ `check_run,deployment_status,pull_request,workflow_run` |
| R7 | An operator can lift a cordon from the CLI (§6) | `make test-integration` | exit 0 | P0 || ✅ in `make test-integration`: `uncordon_returns_a_cordoned_runner_to_active` passed |
| R8 | A cordoned runner keeps one process (§7) | `make test-integration` | exit 0 | P0 || ✅ in `make test-integration`: `a_cordoned_runner_waits_and_resumes_on_uncordon` passed |
| R9 | The live rerun passes on the unmodified fork (§5) | manual: M258_002 Dimension 5.7 record | task ends done on runner B | P1 || MOVED post-deploy (owner-approved, Discovery): runs after #881 deploys, recorded in M258_002 Dimension 5.7 |
| S1 | Declared commands green | `make lint-all`; `make test-unit`; `make test-integration`; `make check-version` | exit 0 | P0 || ✅ `make lint-all` exit 0; `make test-unit` and `make test-integration` as R1/R2; `make check-version` "all versions match 0.90.0" |
| S2 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 || ✅ `gitleaks detect --redact --no-banner --log-opts=origin/main..HEAD`: no leaks found; the full-history scan reports 13 that `origin/main` already holds |

## Dead Code Sweep

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| `durable_task/github/workflow.rs`, `workflow_tests.rs` | `git ls-files rustd/crates/daemon/afd_fleet/src/durable_task/github` | neither file listed |
| `ValidationWorkflow`, `ValidationWorkflows` | `git grep -n -w -E 'ValidationWorkflow|ValidationWorkflows' -- rustd public ui cli` | no output |
| `DurableTaskWorkflow` | `git grep -n -w DurableTaskWorkflow -- rustd public ui cli` | no output |
| `REASON_EXISTING_PR_WORKFLOWS` | `git grep -n -w REASON_EXISTING_PR_WORKFLOWS -- rustd public ui cli` | no output |
| `verify_default` (durable-task meaning) | `git grep -n -w verify_default -- rustd/crates/daemon/afd_fleet` | no output; the `afd_admin` test of the same name is a different meaning and stays |

## Out of Scope

- Hardening `agentsfleet`'s own pull request workflows that load `OP_SERVICE_ACCOUNT_TOKEN`: not planned here; the owner accepted the exposure.
- Lazy restore and btrfs: M260_001.

---

## Product Clarity (authoring record)

1. **Successful user moment** — a person says "Fix the failing check on <PR link>", and the fleet's commits land on that pull request until its checks pass, in a repository nobody prepared.
2. **Preserved user behaviour** — event-draft repairs, read grants and the `task_start` tool call are unchanged.
3. **Optimal-way check** — the most direct way is no workflow inspection at all; this spec reaches it, with GitHub's own permission check also removed.
4. **Rebuild-vs-iterate** — iterate: delete one module and narrow two checks; the task, wait and publication machinery stays.
5. **What we build** — a grant without workflows, binding without workflow reads, completion on statements alone, a write token with workflows write, the App permission update.
6. **What we do NOT build** — an approval card per push (owner: "i want all 3 dropped"); trigger-aware review; secret allowlists.
7. **Fit with existing features** — compounds with M258's cross-runner restore and the check-run wake; must not destabilize event-draft publication.
8. **Surface order** — API first: the grant and target shapes; no CLI or UI change beyond what the access card stops showing.
9. **Dashboard restraint** — the access card shows repository, access and base only.
10. **Confused-user next step** — a refused binding returns `InvalidTarget` with the reason (merged, protected head, wrong base) in the model's reply; `docs/architecture/durable_tasks.md` lists the rules.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** five Sections in dependency order: grant shape, binding, completion, token and App, docs and the live rerun.
- **Alternatives considered:** trigger-aware review of only the workflows a push can start, with tolerant shape rules (rejected by the owner: "i cant have static workflow names"); an approval card before the first push with re-approval when workflows change (rejected: "i want all 3 dropped"); keeping GitHub's missing `workflows` permission as the last guard (rejected: "Yes, remove it").
- **Patch-vs-refactor verdict:** a **patch** because it deletes a guard and narrows two reads without changing the task lifecycle.

## Discovery (consult log)

- **Consults** — Source revision `54e241922` (origin/main, Nov 30, 2026). The guard's shape rules came from `5a1de65a9` (Nov 5, 2026) and the count rule from `70aa4b0f6` (Nov 8, 2026, #815), implementing M236_001 §4. Measured refusals and the dev App's declaration (`gh api apps/agentsfleet-dev`: events `pull_request`; permissions contents write, metadata read, pull requests write) are in the M258_002 Dimension 5.7 run notes. Owner decisions, Nov 30, 2026 (times not recorded):
  > Owner (Indy, Nov 30, 2026): "i cant have static workflow names that is stupid and crap thinking" — context: the grant's `validation_workflows` list.
  > Owner (Indy, Nov 30, 2026): "i dont want a tighter control, but a logical reasoning on the proposal so i can signoff" — context: the direction of the change.
  > Owner (Indy, Nov 30, 2026): "i want all 3 dropped" — context: the fleet-may-not-edit-workflows refusal, the per-push approval with an unchanged-workflow check, and the self-hosted runner refusal.
  > Owner (Indy, Nov 30, 2026): "Yes, remove it" — context: answering "Remove GitHub's last workflow guard too? … Then the fleet's pushes may edit `.github/workflows/*`, and GitHub runs the edited workflow, with that repo's secrets, on the same push."
  > Owner (Indy, Nov 30, 2026): "IF THE USER SAYS TO CHECK FOR OTHER LIKE VERCEL GREPTILE THE ITS ON THE MODEL TO CHECK THAT." — context: whether checks from other apps count toward done.
  > Owner (Indy, Nov 30, 2026): "ALL THE STATIC CHECKING CRAP FROM CODE ON GITHUB MUST GO, ITS GOVERENTED BY THE USER ON WHAT THEY WANNA DO" — context: the daemon's native check gate on completion.
  > Owner (Indy, Nov 30, 2026): "DONOT TIGHTEN TOO MUCH BEYOND WHAT THE FUNCTION HAS TO DO  Durable Task ensure durability thats it." — context: the spec's scope.
  > Owner (Indy, Nov 30, 2026): "you seems to have found little bugns like crash-looping, cordon, drain or what ever the opposite must be available and so, and get the spec to done" — context: §6-§8.
  > Owner (Indy, Nov 30, 2026): "just add that in your spec" and "dont make new spec" — context: §6-§8 live in this spec.
- **Dimension 4.3 evidence** — `gh api orgs/agentsfleet/installations` on Nov 30, 2026 at 22:56 IST (17:26 UTC), installation 147781368 of `agentsfleet-dev`: events `check_run`, `deployment_status`, `pull_request`, `workflow_run`; permissions `actions: read`, `checks: read`, `contents: write`, `deployments: read`, `metadata: read`, `pull_requests: write`, `workflows: write`. Indy saved the App and accepted it on the installation.
- **Model reviews** — Greptile on #881: 4 findings (3 P2, 1 P1), all valid and fixed: per-workflow latest attempt hid separate runs (removed with the check gate); the removal searches matched this spec; `recheck` missed other apps' check runs; §7's `stop_running` could not resume. The EGM review runs before this leaves `pending/`.
- **Open blockers** — none.
- **Deferrals and transfers** — R9, the M258_002 Dimension 5.7 rerun, moves to after #881 deploys, because it runs against the deployed daemon.
  > Owner (Indy, Nov 30, 2026): "Yes, defer R9 to post-deploy and merge (Recommended)" — context: answering whether R9 may be marked post-deploy and the spec closed before the merge.
  > Owner (Indy, Nov 30, 2026): "so then merge and continue to verify the  M258_002 Dimension 5.7 rerun on the linkwarden fork" — context: R9 runs after the merge.
