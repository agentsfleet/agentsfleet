<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M265_001: A fleet's chat runs beside its tasks, and steers them

**Prototype:** v2.0.0

**Milestone:** M265

**Workstream:** 001

**Date:** Dec 06, 2026

**Status:** IN_PROGRESS

**Priority:** P1, a person's message waits up to a task's whole run, and on Dec 05, 2026 five of eight resumed task runs stopped before reading the person's message

**Categories:** API, CLI, DOCS, UI

**Batch:** B1, stands alone; M265_002 (the speed cleanup) follows it in the same pull request (PR)

**Depends on:** M262_001 (done) found the faults §1 to §3 fix; M258_002 (done) left Dimension 5.7's end-to-end test for this spec.

**Provenance:** LLM-drafted (claude-opus-5-5, Dec 06, 2026), from the M262_001 R6 rerun on dev (Dec 05, 2026), an Elephant-Goldfish Model (EGM) brainstorm of six reviewers, and three EGM reviews of this draft, all at `3878295b4`

**Canonical architecture:** `docs/architecture/durable_tasks.md` §Human input while a task runs and §How a task runs; `docs/architecture/data_flow.md` §Assignment and the fence; `docs/architecture/thread_model.md` §thread.threads

---

## Overview

**Goal (testable):** A person's message to a fleet is assigned while that fleet's tasks run, and the fleet's model controls those tasks with text it writes.

**Problem:** A fleet has one `thread.threads` row and one fencing token, so it runs one thing at a time (`data_flow.md`, §Assignment and the fence). A task's run takes up to ten minutes, and a person's "report status" waits behind it. The Dec 05, 2026 run on dev (M262_001, Discovery, R6 rerun) found five more faults:

1. A resumed task run's goal check, before its first model call, stopped 5 of 8 runs before the model read the person's message.
2. A task's first run read the chat's turns as its own and declined to start "itself".
3. `task_input` hands a task the person's whole sentence, so a line meant for the chat reaches the task.
4. The chat sent 5 of 15 messages nowhere or to the wrong place.
5. A task that published and then blocked never heard its failing check.

The chat cannot pause or cancel a task, cannot message two tasks from one message, and a task started from another task's report is refused. Two tasks on one pull request break once one publishes.

**Solution summary:** Each task gets a `thread.threads` row of its own that holds only its fence. Every turn stays on the fleet's thread: the chat's queue is the turns with no task id, and a task's queue is the turns with its id. Assignment locks the row of the queue it serves, so chat and tasks run at the same time. A task reports every stop to the chat as a turn. The fleet's model writes the text a task reads, reaches several tasks from one message, and pauses, resumes and cancels them. A task's work shows in the conversation labelled with its name. Several tasks share one pull request.

**Design flow:**

```
person ─► turn (no task id) ──► fleet's row ─► chat run ── task_start / task_input{text} / task_control
                                                   │
task A ◄── fleet.durable_task_inputs ◄─────────────┘     (read at A's next action boundary)
A's continuation turn (task id A) ─► A's row ─► A's run ─► settles A
A stops (done │ blocked │ paused │ cancelled │ exhausted │ asks) ─► report turn (no task id) ─► chat run
conversation: person turns, chat replies, and each task's runs as a block labelled with the task
```

## PR Intent & comprehension handshake

- **PR title (eventual):** feat(tasks): run a fleet's chat beside its tasks, and steer them
- **Intent (one sentence):** A person talks to a fleet while its tasks work, and the fleet routes, steers and reports on those tasks without making the person wait.
- **Authoring handshake:** The request: "i would just drop a message in the chat and it has to be go to the tasks if you find that its for that task, if you have multiple tasks then you pick and send it, if its not for then then you find and answer." Restated: the person never addresses a task; the fleet's model decides whether a message is for a task, which task, or for itself, and the person keeps talking while tasks work. ASSUMPTIONS I'M MAKING: 1. A task stays a durable task; subagents stay inside one run, with their own tools. 2. Turns never leave the fleet's thread. 3. Nothing is capped. 4. No backward compatibility; the runner protocol `VERSION` moves once.
- **Implementer handshake:** recorded in the PR Session Notes at PLAN, before any edit (SPEC-HANDSHAKE).

## Implementing agent — read these first

1. `rustd/crates/daemon/afd_fleet/src/run/sql/run/assign_turn_head.sql` — locks a fleet's row, raises its fence and picks the head turn; §4 changes which row it locks.
2. `rustd/crates/daemon/afd_fleet/src/durable_task/report/settle.rs` — task state changes after a run; `continue_ready` stages a turn the way §5's report turn is staged.
3. `rustd/crates/runner/afr_agent/src/loop/durable_task.rs` — the runner's task loop: the recovered first check (§2), the reply texts (§7) and the input read at each action boundary.
4. `rustd/crates/runner/afr_tools/src/verbs/tasks/mod.rs` — `task_start` and `task_input` as the model sees them (§6).
5. `docs/architecture/durable_tasks.md` — the task lifecycle every Section edits.

## Files Changed (blast radius)

Line counts and hit lists are at `3878295b4`.

| File | Action | Why |
|------|--------|-----|
| `docs/v2/pending/M265_001_P1_API_CLI_DOCS_UI_CHAT_RUNS_BESIDE_ITS_TASKS.md` | EDIT, then move through `active/` to `done/` | this spec |
| `rustd/crates/daemon/afd_db/schema/20261108123650_thread_threads.sql` | EDIT | `ck_threads_id_is_fleet` goes; no column is added (§4) |
| 47 of the 51 statement files that read `thread.threads`, listed in §4 | EDIT | each names its run's row (§4); the two fleet inserts and `afd_runner`'s `census.sql` and `clear_dropped_parks.sql` need no edit |
| `rustd/crates/daemon/afd_fleet/src/run/{history_assignment.rs,context.rs,memory.rs,fence/mod.rs}` | EDIT | a task run gets no history or summary (§1); memory proves the calling run's fence (§4) |
| `rustd/crates/daemon/afd_fleet/src/durable_task/{run.rs,control.rs,continuation.rs,types.rs,usage.rs,inputs/**,accept/**,bindings/**,input_receipt/**}` | EDIT | the run carries its task id from insert (§4); a report at every stop (§5); model-written text and a binding per call (§6) |
| `rustd/crates/daemon/afd_fleet/src/durable_task/report/{settle.rs,mod.rs,prepare.rs}`, new `report/report_turn.rs` | EDIT, CREATE | a published task that blocks arms its wait (§3); the report turn (§5); an unread input settles `ready` (§6) |
| `rustd/crates/daemon/afd_fleet/src/durable_task/{waits/sql/waiting_on_head.sql,waits/sql/wake.sql,waits/wake.rs,lifecycle.rs}` | EDIT | the wake accepts `blocked`, and the trait's doc says so (§3) |
| `rustd/crates/daemon/afd_fleet/src/durable_task/github/{preflight.rs,publish.rs}`, `effects/sql/*.sql` | EDIT | a moved head moves the task to it (§8) |
| `rustd/crates/daemon/afd_db/schema/{20261108125100_thread_turns.sql,*_fleet_durable_task_items.sql,*_fleet_durable_task_inputs.sql,20261108131900_connector_person_links.sql}` | EDIT | `plan`, `plan_digest`, their check and trigger go, and `fleet.durable_task_person_allowed` drops its two `plan IS NOT NULL` predicates; `source_start` and `source_end` give way to `text` (§6) |
| `rustd/crates/daemon/afd_turns/src/{incoming.rs,view/steer/disposition.rs,view/history/**}` | EDIT | the report producer (§5); the steer answer (§2, §4); a task turn's title in history (§7) |
| `rustd/crates/daemon/afd_gate/src/policy/{catalog.rs,build/mod.rs}` | EDIT | no task tool for a task run (§1); `task_control` (§6) |
| `rustd/crates/daemon/afd_http/src/route/runner.rs`, `afd_api_runner/src/{lib.rs,openapi.rs,handler/**}`, `afd_http/tests/{route_inventory.rs,route_meta_total.rs}`, `public/openapi.json` | EDIT | the control route and the changed verb and memory bodies (§4, §6) |
| `rustd/crates/protocol/af_wire/src/{durable_task/**,protocol/mod.rs,memory/**,run/**}` | EDIT | `task_input` text, per-call bindings, control, memory by run, task records; `VERSION` v9 to v10 |
| `rustd/crates/runner/afr_agent/src/{loop/durable_task.rs,loop/durable_task_replies.rs,loop/construction.rs,loop/summary.rs,prompt/mod.rs}`, new `prompt/tasks.rs` | EDIT, CREATE | the recovered check goes (§2); the identity line, history labels and task records (§1, §7); the reply at a run's time limit (§7) |
| `rustd/crates/runner/afr_tools/src/verbs/tasks/**` | EDIT | `task_input{text}`, `task_control` (§6) |
| `rustd/crates/runner/afr_supervisor/src/{run_loop/build.rs,run_loop/recovery.rs,run_loop/durable_task_workspace.rs,recovery/restore.rs}` | EDIT | a task run keeps the fleet's park (§4); a checkpoint whose commit is not the task's head restores its conversation onto a fresh checkout (§8) |
| tests beside each crate above, `afd_api/tests/runner_plane/**`, `afd_fleet/tests/integration_durable_tasks/{transition_events.rs,fold_barrier.rs}`, `af_e2e/tests/e2e_suite.rs`, new `rustd/crates/e2e/af_e2e/tests/fixtures/routing_golden.json` | CREATE, EDIT | every Dimension; `transition_events.rs:116` asserts today's `blocked` on an unread input and `fold_barrier.rs` asserts the fold stopping at a task turn, rewritten in §6 and §4 |
| `ui/packages/app/components/domain/{conversation,activity,tasks}/**`, `ui/packages/app/lib/streaming/**`, new `ui/packages/app/tests/e2e/fleet-task-progress.spec.ts` | EDIT, CREATE | labelled task blocks and the question card (§7) |
| `deploy/fly/agentsfleetd-{dev,prod}/agentsfleetd.toml`, `afd_fleet/src/durable_task/config.rs` | EDIT | the four task-count settings go (§6), approved by the owner on Dec 06, 2026 |
| `docs/architecture/{durable_tasks.md,data_flow.md,thread_model.md,scaling.md}` | EDIT | the row per task, the report turn, the message rules and no caps |
| `VERSION` and the files `make check-version` keeps in step | EDIT | the release that ships this |
| `docs/reviews/m265-schema/**` | CREATE | the schema review M265_002 is written from, and the handoff (Discovery, Handoff) |
| changelog entry in `~/Projects/docs` | EDIT | chat, steer and task behaviour; committed on that repository's own branch after merge |
| `.github/workflows/acceptance-ten-fleets.yml` | EDIT | Indy-approved, outside M265: remove `+clerk_test` from the three standing fixture emails |
| `cli/test/acceptance/fixtures/clerk-admin.ts` | EDIT | Indy-approved, outside M265: add `dropScopes` to revoke granted platform scopes |
| `cli/test/acceptance/fixtures/clerk-admin.test.ts` | EDIT | Indy-approved, outside M265: cover `dropScopes` while keeping non-platform scopes |
| `cli/test/acceptance/platform-operator-live.spec.ts` | EDIT | Indy-approved, outside M265: drop the four platform admin scopes in `afterAll` |
| `rustd/crates/daemon/main/src/serve/{test_util.rs,mod.rs,runtime/mod.rs}`, `rustd/crates/daemon/main/src/preflight/{config.rs,mod.rs}` | EDIT | Indy-approved, Dimension 8.4 (Indy, Dec 07, 2026 01:50 PM IST (08:20 UTC): "Yes was that your questions, go ahead and fix the local"): the test-only `boot_with_github_client`: a `test-util` config field hands the plane a client that pins `api.github.com` to a local fake; the production guard and URL are unchanged |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/{github_server.rs,github_server/exchange.rs,checkpoint_server/tls.rs}` → `rustd/crates/daemon/afd_fleet/src/test_util/{github/mod.rs,github/exchange.rs,tls.rs}` | MOVE | Indy-approved, Dimension 8.4 (Indy, Dec 07, 2026 01:50 PM IST (08:20 UTC): "Yes was that your questions, go ahead and fix the local"): the fake GitHub, its token exchange and its TLS helper behind afd_fleet's `test-util` feature, shared with `af_e2e`; the shared-pull-request scripts move with them from `shared_pr/fixture.rs` |
| `rustd/crates/daemon/afd_fleet/{Cargo.toml,src/test_util/mod.rs}`, `afd_fleet/tests/integration_durable_tasks/decisions/{mod.rs,checkpoint_server.rs,github_authority.rs,github_readback.rs,publication_*.rs,preflight/**,report_wait/**,shared_pr/**}` | EDIT | Indy-approved, Dimension 8.4 (Indy, Dec 07, 2026 01:50 PM IST (08:20 UTC): "Yes was that your questions, go ahead and fix the local"): the `test-util` dependencies, and each test importing the moved fake |
| `rustd/crates/e2e/af_e2e/tests/integration_recovery_process/custody.rs` → `af_e2e/tests/support/custody.rs` | MOVE | Indy-approved, Dimension 8.4 (Indy, Dec 07, 2026 01:50 PM IST (08:20 UTC): "Yes was that your questions, go ahead and fix the local"): `Custody` shared by the recovery suite and Dimension 8.4 |
| `rustd/crates/e2e/af_e2e/{Cargo.toml,tests/e2e_suite.rs,tests/integration_recovery_process/{mod.rs,chain.rs,effect_receipt.rs,uncommitted.rs},tests/support/{definition_code.rs,definition_install/{mod.rs,fleet.rs}},tests/integration_rust_runner_durable_tasks/{mod.rs,harness.rs}}`, new `tests/integration_rust_runner_durable_tasks/failing_pr.rs` | EDIT, CREATE | Indy-approved, Dimension 8.4 (Indy, Dec 07, 2026 01:50 PM IST (08:20 UTC): "Yes was that your questions, go ahead and fix the local"): the Dimension 8.4 test, its `pr-fixer` holding, the publishing install, a stored pull-request target and a supervisor that fetches from a local origin |
| `playbooks/operations/runner_onboarding/001_playbook.md` | EDIT | Indy-approved, outside M265 (Indy, Dec 07, 2026 02:01 PM IST (08:31 UTC): "yes 64 in this PR", then "change 16 to 64"): the enrolment policy's `worker_count` goes from 4 to 64, the `MAX_WORKERS` ceiling; the host's memory and disk admission holds it lower |
| `rustd/crates/foundation/af_core/src/{error_code/durable_task.rs,error_code/mod.rs,problem/durable_task.rs}` | EDIT | Indy-approved, Dimension 8.5 (Indy, Dec 07, 2026 03:53 PM IST (10:23 UTC): "Go ahead with the fix yet. But why did M265_* fail to fix this"): `UZ-DT-011` (409), a base another task is still saving: its family const, `REGISTRY` row and problem entry |
| `rustd/crates/daemon/afd_fleet/src/durable_task/{refusal.rs,refusal_tests.rs,observe.rs,checkpoint/base.rs,checkpoint/sql/retire_unfinished_base.sql}` | EDIT | Indy-approved, Dimension 8.5 (Indy, Dec 07, 2026 03:53 PM IST (10:23 UTC): "Go ahead with the fix yet. But why did M265_* fail to fix this"): an unfinished base answers `BasePending` and logs `dt_checkpoint_base_pending`; a base whose only plan's window ended is retired |
| `rustd/crates/runner/afr_supervisor/src/recovery/{capture.rs,tests/mod.rs}`, new `recovery/tests/capture_base.rs` | EDIT, CREATE | Indy-approved, Dimension 8.5 (Indy, Dec 07, 2026 03:53 PM IST (10:23 UTC): "Go ahead with the fix yet. But why did M265_* fail to fix this"): the capture plans the same operation again on the runner's backoff while the base is pending, until it is saved or the run stops |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/{checkpoint_refusals/plan.rs,shared_pr/mod.rs}`, new `shared_pr/shared_base.rs` | EDIT, CREATE | Indy-approved, Dimension 8.5 (Indy, Dec 07, 2026 03:53 PM IST (10:23 UTC): "Go ahead with the fix yet. But why did M265_* fail to fix this"): the pending refusal and its event; two tasks sharing one base; a base whose saver's window ended |
| `rustd/crates/runner/afr_agent/src/loop/{mod.rs,recovery_boundary.rs,history_tests/earlier_calls.rs}`, `rustd/crates/runner/afr_agent/tests/golden/offered_tools.json` | EDIT | Indy-approved, Dimension 8.6 (Indy, Dec 07, 2026, about 10:24 PM IST (16:54 UTC): "if there are fixes needed then so be it, lets push and test", after "i dnt get blocked like this"): a fresh run answering an access card resumes at the access call's result, as a restored run does, with no "approved" message from the person after it; the golden file carries `task_start`'s new description (its code is the `afr_tools/src/verbs/tasks/**` row, §6) |
| `rustd/crates/runner/afr_agent/src/loop/{mod.rs,conversation.rs,construction.rs,durable_task.rs,durable_task_effects.rs,finish.rs,answer_tests.rs,durable_task_tests/behavior/{mod.rs,replies.rs,effects.rs,recovery_fixture.rs}}`, `docs/architecture/durable_tasks.md` | EDIT | Indy-approved, Dimension 8.22 (Indy, Dec 08, 2026, about 09:40 AM IST (04:10 UTC): "On #903 (Recommended)"): a run off its head stops and saves nothing, and the page says so. The question-answer resume moves beside the conversation, which keeps `mod.rs` inside its 350 lines, and `a_resumed_run_with_no_question_waiting_reads_the_answer_as_a_message` covers its branch that had no test |
| `rustd/crates/daemon/afd_fleet/src/durable_task/checkpoint/{plan.rs,commit.rs}`, `rustd/crates/runner/afr_agent/src/{testing.rs,loop/{construction.rs,durable_task.rs}}`, `rustd/crates/daemon/main/src/serve/guarded.rs`, new `rustd/crates/e2e/af_e2e/tests/integration_rust_runner_durable_tasks/{another_host.rs,failing_check.rs,pr_waits.rs,unjudged.rs}`, new `rustd/crates/daemon/afd_fleet/src/test_util/github/{listener.rs,script.rs,tests.rs}`, `docs/architecture/checkpoints.md` | EDIT, CREATE | Indy-approved, review repairs to Dimensions 8.4 to 8.6 (Indy, Dec 07, 2026, about 10:24 PM IST (16:54 UTC): "if there are fixes needed then so be it, lets push and test"): a base whose saver's run is gone retires at the next plan, and nothing is saved over a retired base; only a `request_access` call ends the resumed conversation, so a web host's decision still arrives as a message; two test constants bind to production's; three test files over the line cap split by concern; the shared-base wait in the checkpoint page |
| `rustd/crates/runner/afr_supervisor/src/run_loop/{recovery.rs,durable_task_workspace.rs,recovery_capture.rs}`, `rustd/crates/runner/afr_supervisor/src/recovery/{admission.rs,mod.rs,tests/{session.rs,capture.rs,capture_busy.rs}}`, new `recovery/capture_wait.rs` | EDIT, CREATE | Indy-approved, review repair to Dimension 8.5 (Indy, Dec 07, 2026, about 10:24 PM IST (16:54 UTC): "if there are fixes needed then so be it, lets push and test"): a capture waiting for another task's base gives the host's file slot back for each pause and holds one again before it plans. Asked at 10:45 PM IST (17:15 UTC) on Dec 07 whether to fix this here or in a follow-up, Indy answered "well want this already fixed?", which names neither, so the fix rests on the quote above |
| `rustd/crates/daemon/afd_fleet/src/error/classify/durable_task.rs`, `rustd/crates/daemon/afd_api_runner/src/handler/runner/durable_task_checkpoints/{mod.rs,plan.rs,commit.rs}`, new `durable_task_checkpoints/tests.rs`, `rustd/crates/daemon/afd_api_runner/Cargo.toml`, `rustd/Cargo.lock` | EDIT, CREATE | Indy-approved, review repair to Dimension 8.5 (Indy, Dec 07, 2026, about 10:24 PM IST (16:54 UTC): "if there are fixes needed then so be it, lets push and test"): the `409 UZ-DT-011` body names `current_state` `saving` and the `409 UZ-DT-002` for a retired base names `retired`, as HTTP-STATEEXT asks of a 409; `serde_json` is a dev dependency of the test that reads the body |

The reviewed Fleet Conversation, Team invites, and terminal changes in PR #905 add the paths below. The guest kernel pin is also in scope.

| File | Action | Why |
|------|--------|-----|
| `cli/src/commands/fleet/{steer-turns.ts,tool-activity.ts,tool-receipts.ts,tool-resource-receipts.ts,triggers.ts}` | EDIT, CREATE | Format live steering, tool receipts, and trigger summaries. |
| `cli/src/commands/pet/{orbit-kitty.ts,orbit-pixels.ts,orbit.ts,play.ts}` | EDIT | Draw and run the approved Orbit court in graphics and character modes. |
| `cli/src/{commands/schedule/read.ts,output/progress.ts,services/output.ts}` | EDIT | Keep schedule formatting and terminal progress consistent. |
| `docs/DESIGN_SYSTEM.md` | EDIT | Record the approved Conversation, Team, and loading design. |
| `rustd/crates/daemon/afd_fleet/src/{durable_task/stop_report.rs,run/commit/mod.rs,run/sql/history/mod.rs,run/sql/history/select_gate_asking_turn.sql}` | EDIT, CREATE | Settle task reports once and retain the original question in history. |
| `rustd/crates/daemon/afd_fleet/tests/{integration_durable_tasks/decisions/stop_reports.rs,integration_durable_tasks/decisions/stop_reports_delivery.rs,integration_run_gates/waiting_wake.rs}` | EDIT | Exercise task report delivery, replay, and question wake-ups. |
| `rustd/crates/daemon/afd_turns/{src/sql/stage_without_fleet_lock.sql,src/stage/mod.rs}` | EDIT | Record a settled task notification without opening a second run. |
| `rustd/crates/runner/afr_supervisor/{Cargo.toml,src/recovery/lineage_walk_tests.rs}` | EDIT | Make the checkpoint fixture deterministic on a coarse filesystem clock. |
| `rustd/guffbolt/{src/drive/state.rs,src/transcript/mod.rs,src/transcript/tests.rs}` | EDIT | Put a deferred answer beside its asking tool call when restoring the transcript. |
| `tests/fixtures/fleet-tool-cases.json` | EDIT | Keep tool examples shared by the reference and the rendered Conversation. |
| `ui/packages/app/app/(dashboard)/invites/{[inviteId]/page.tsx,actions.ts,components/InvitesView.test.tsx,components/InvitesView.tsx,copy.ts,load.ts,loading.tsx,page.tsx}` | EDIT, REMOVE | Route an invitation to Team and retire the standalone invite view. |
| `ui/packages/app/app/(dashboard)/settings/members/{actions.ts,components/MembersView.inviting.test.tsx,components/MembersView.tsx,components/TeamTable.tsx,copy.ts,page.tsx}` | EDIT | Accept incoming invitations in the Pending invitations section on Team. |
| `ui/packages/app/app/{(dashboard)/w/[workspaceId]/fleets/[id]/components/ChatView.tsx,(dashboard)/w/[workspaceId]/fleets/[id]/page.tsx,globals.css}` | EDIT | Apply the reviewed Fleet Conversation layout and sidebar section spacing. |
| `ui/packages/app/components/domain/shared/{chat/ChatFailure.tsx,chat/ChatQuote.test.tsx,chat/ChatQuote.tsx,chat/ChatThread.tsx,summary/FleetWorkSidebar.tsx,summary/WorkSection.tsx}` | EDIT | Align chat actions, disclosures, and the sidebar with the Conversation reference. |
| `ui/packages/app/components/layout/{InviteNotice.test.tsx,InviteNotice.tsx,ResourceHeader.test.tsx,ResourceHeader.tsx}` | EDIT | Show invitation and resource states in dashboard navigation. |
| `ui/packages/app/tests/e2e/acceptance/{fleet-stream-transport.spec.ts,prime-linkwarden-restore.spec.ts,team-members.spec.ts}` | EDIT | Exercise real invitation, recovery, and streamed Conversation workflows. |
| `ui/packages/app/tests/e2e/fixtures/{chat-alignment-probe.tsx,fleet-receipt-screenshot.ts,fleet-tool-visuals.ts,refresh-visual-probe.tsx,resource-settings-actions.ts,summary-columns.ts,task-progress-probe.tsx}` | EDIT | Provide recorded events and layouts for browser verification. |
| `ui/packages/app/tests/e2e/{auth-theme.spec.ts,chat-alignment.spec.ts,chat-elements.spec.ts,chat-typography.spec.ts,conversation-state-parity.spec.ts,empty-fleet-design.spec.ts,fleet-config-summary.spec.ts,fleet-summary-layout.spec.ts}` | EDIT | Verify the reviewed desktop and phone Conversation and loading states. |
| `ui/packages/app/tests/e2e/{fleet-tool-catalog.spec.ts,launch-review-summary.spec.ts,ux-summary.spec.ts,wake-pulse.spec.ts,web-research-chat.spec.ts}` | EDIT | Verify the reviewed desktop and phone Conversation and loading states. |
| `ui/packages/app/tests/{account-setup.test.tsx,cli-auth-page.test.ts,dashboard-layout-invites.test.tsx,dashboard-placeholder.test.ts,fleet-chat-elements.test.tsx,fleet-conversation-approval.test.tsx,fleet-thread/role-activity.test.ts}` | EDIT | Verify task controls, turn history, invitation routes, and readable receipts. |
| `ui/packages/app/tests/{fleet-tool-calls.fixtures.ts,fleet-tool-calls.runner.test.tsx,fleet-tool-calls.test.tsx,fleet-tool-catalog.test.ts,fleet-tool-elements.test.tsx,fleets-routes/detail-views.test.ts}` | EDIT | Verify task controls, turn history, invitation routes, and readable receipts. |
| `ui/packages/app/tests/{helpers/subagent-title-comparison.ts,helpers/task-reads.ts,invites-server.test.ts,loading-states.test.ts,members-server.test.ts,native-task-pr-badge.test.tsx,task-change-transport.test.ts,task-controls.test.tsx}` | EDIT, CREATE | Verify task controls, turn history, invitation routes, and readable receipts. |
| `ui/packages/app/tests/{task-detail-controls.test.tsx,task-history-sidebar.test.tsx,task-read-transport.test.ts,task-repository-progress.test.tsx,work-context-sections.test.tsx,work-context.test.tsx}` | EDIT | Verify task controls, turn history, invitation routes, and readable receipts. |
| `ui/packages/design-system/{src/design-system/Spinner.test.tsx,src/design-system/Spinner.tsx,src/interactions.css,src/tokens.css}` | EDIT | Implement the approved Signal tiles and test loading accessibility. |
| `ui/packages/app/components/assistant-ui/TerminalBlock.tsx`, `ui/packages/app/components/domain/shared/{chat/{ChatComposerFrame.tsx,ChatMessageRow.tsx,FleetMarkdown.tsx},identity/FleetTimestamp.tsx}` | EDIT | Match the approved Conversation typography, spacing, and expanded output. |
| `ui/packages/design-system/src/design-system/DashboardPanel.tsx` | EDIT | Align the inline output frame and header with the reference. |
| `ui/packages/app/tests/e2e/{acceptance/fleet-reply-parts.spec.ts,fixtures/summary-appearance.ts,fleet-steer-row.spec.ts,tool-row-parity.spec.ts,turn-surfaces.spec.ts,ux-review.spec.ts}` | EDIT, CREATE | Compare the rendered Conversation and five-file overview with the approved prototype in both themes. |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/behavior/recovery.rs` | EDIT | Verify that a restored task stops if the runner cannot confirm the receipt for the steer intended to answer its saved question. |
| `scripts/local-dev-test.sh` | EDIT | Exercise infrastructure refusal through the acceptance launcher and verify that Docker failure precludes database creation, migration, and serving. |
| `rustd/crates/guest/afg_entry/src/{track/tests/mod.rs,vm/tracker.rs}` | EDIT | Run each privileged fanotify fixture on its own filesystem so kernel coverage workers cannot share their event queues. |
| `scripts/toolbox/guest.txt` | EDIT | Advance the guest kernel to the approved fix for CVE-2026-74752. |

## Applicable Rules

- **`domains/sql.md`** — SCH (schema files edited in place before the first production deploy; no static strings), SQL-FILE, SQL-UPSERT (the task row's insert), TXN (assignment's one transaction).
- **`languages/rust.md`** — ERR-RS, RS-FROM, RS-MAPERR for the new refusals; RS-UNWRAP; the combinator table.
- **`domains/http.md`** — HTTP-GARDE: `task_input`'s `text` is bounded by the run frame, never an invented length.
- **`domains/http-surface.md`** — `public/openapi.json` regenerated with `--no-banner`.
- **`domains/logging.md`** — LOG-EVENT, LOG-FIELDS for the two new events.
- **`tests.md`** — TNM, TEST-NEG, TEST-LANE (a test needing Postgres is named `integration_*`), TEST-ERROR (refusals assert their code).
- **`languages/typescript.md`** — TS-TESTFILE for the conversation block's Vitest cases.
- **`code.md`** — CODE-SEAM: a new read widens the existing reader of that key.
- **Owner's build rules** (Discovery, Owner rulings) — extend an existing trait or statement before adding one; borrow over `clone()`; a decision with no I/O is a pure function its test calls directly; a file lives in the crate that owns its responsibility; no Section adds a statement to a hot path without naming why; any new timeout, setting or flag is listed for the owner in the PR Session Notes with the force behind its number (`.orly/LOCAL.md`, No invented limits).

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `make lint-all` | yes | Rust in ten crates, TypeScript in the app |
| `make test-unit`, `make test-integration` | yes | new and rewritten tests in every Section |
| `make test-integration-kvm` (Linux) | yes | Dimensions 4.8, 4.9 and 8.4 start a runner; run on a Linux machine |
| OpenAPI drift | yes | runner routes are published (`public/openapi.json`, e.g. `/v1/runners/me/runs/{run_id}/durable_tasks/bindings`); regenerated in §4 and §6 |
| Runner protocol `VERSION` | yes | v9 to v10 in §4, the first Section that changes the wire; later Sections edit v10 in place, since nothing ships between them |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes | `settle.rs` (346) gains `report/report_turn.rs`; `prompt/mod.rs` (315) moves the task block into `prompt/tasks.rs`; `durable_task.rs` (298) keeps replies in `durable_task_replies.rs` |
| Playwright, `make dry-app` | yes | §7 changes a rendered page; its spec runs locally |

## Prior-Art / Reference Implementations

- **Reference:** `continue_ready` in `settle.rs:305`, which stages a turn under a producer key — §5's report turn mirrors it. `assign_inputs.sql`'s fold, which §4 teaches to skip a task's turn. `fence/lock_memory_fleet.sql`, which already serializes memory saves per fleet, so a chat run and a task run saving at once need no new rule. The checkout in `durable_task_workspace.rs`, which §8 reuses on a moved head.
- **Divergence:** the brainstorm weighed a thread per task with its turns on it; it changes about 83 statement files against the 47 here, and drops task turns from the fleet's history, Stop and cost readers (Discovery).

## Sections (implementation slices)

### §1 — A task run knows it is the task, and the chat knows a task's work is the task's

A task run carries no fleet history and no fleet summary: `history_assignment.rs` returns nothing for a task's continuation. A first run has no turns of its own, and a later run opens on its saved conversation (`afr_agent/src/loop/mod.rs:119-129`); the task's objective and accepted inputs come in its own block (`mod.rs:112-119`). A task run is offered no task tool: `offered(judged && !durable_task)` (`afd_gate/src/policy/build/mod.rs:75`). Its instructions open: "You are the task «title» of this fleet; your work is this task's objective, and the fleet's chat is not yours to answer." A chat run keeps every task turn in its history labelled with the task's title and id, with none of that turn's tool calls.

- **Dimension 1.1** — the identity line opens a task run → DONE — Test `a_task_run_opens_as_the_task` (unit, `afr_agent` prompt tests): a task context titled "lint-fixer" → instructions open with the line naming "lint-fixer" and hold no "The fleet has no unfinished task." False pass rejected: a chat run gets no identity line.
- **Dimension 1.2** — a task run gets no fleet history → DONE — Test `integration_a_task_run_is_assigned_no_fleet_history` (integration): three finished chat turns and a compaction summary, then the task's continuation → the payload holds no turn and no summary; a chat turn assigned next still carries all three.
- **Dimension 1.3** — a task run gets no task tool → DONE — Test `a_task_run_is_offered_no_task_tool` (unit, `afd_gate`): `durable_task` true → offered tools exclude `task_start` and `task_input`; false and judged → both included.
- **Dimension 1.4** — the chat reads a task turn as the task's → DONE — Test `integration_a_chat_run_reads_a_task_turn_as_that_tasks` (integration): a finished task turn with two tool-call items → the chat run's history row names the task's id and title and carries no tool call.

### §2 — A resumed task acts on a new message, and replies tell the truth

A recovered task run no longer runs a goal check before its first model call: `durable_task.rs:70-75` and `RECOVERED` go, and the check runs after the model answers (`on_answer`, `durable_task.rs:94-106`), as for any run. A run woken by a failing check is recovered with no input (`continuation.rs:104-106`), so this is the only form that also fixes the check-wake path. A person's send while only a task run is live answers `queued`, never `folded`: no task run claims an unbound message (`queued_boundary.rs`; `inputs/mod.rs:225` always binds `$12` `None`, so the `assigned` write in `pending_inputs.sql` is dead and goes).

- **Dimension 2.1** — a resumed run with a new input calls the model first → DONE — Test `a_resumed_run_calls_the_model_before_any_goal_check` (unit, `afr_agent` task loop): recovered, one accepted input past the cursor → the first event is a model call whose request holds the input's text; no goal call precedes it.
- **Dimension 2.2** — a run woken by a check calls the model first → DONE — Test `a_check_woken_run_calls_the_model_before_any_goal_check` (unit): recovered with no input → the first event is a model call; the one goal call follows the model's answer. False pass rejected: `replacement_assesses_authenticated_history_before_another_model_action` (`recovery.rs:182`) is rewritten to this, not deleted.
- **Dimension 2.3** — no reply names recovery → DONE — Test `no_reply_says_recovery_reconciled` (unit, `replies.rs`): every `GoalNext` with an empty answer → a reply without "Recovery reconciled".
- **Dimension 2.4** — a send during a task run is not folded → DONE — Test `a_send_during_a_task_run_is_never_folded` (unit, `afd_turns` disposition): a live task run → not `Folded`, `folded_into_turn_id` none; a live chat run → `Folded`, unchanged.

### §3 — A task that published hears its check

When a task with a confirmed publication settles `blocked`, `prepare.rs` reads its dependency as it does for `Waiting` (`prepare.rs:34`) and `transition` re-arms the wait on the published head after cancelling the old one (`settle.rs:280`); `report/mod.rs:106`'s recheck takes the same path. The wake (`waiting_on_head.sql`, `wake.sql`) accepts `blocked` beside `waiting` and still wakes every task waiting on the head. It stays one-shot: the first finished check cancels the wait.

- **Dimension 3.1** — a blocked publisher wakes once → DONE — Test `integration_a_blocked_task_that_published_wakes_once` (integration): publish head H, settle `blocked` → a finished check on H makes the task `ready` at generation +1; a second check on H changes nothing.
- **Dimension 3.2** — every waiter on a head wakes → DONE — Test `integration_every_task_waiting_on_a_head_wakes` (integration): A blocked after publishing H, B moved onto H and waiting → a check on H wakes both.
- **Dimension 3.3** — a blocked task that never published hears nothing → DONE — Test `integration_a_blocked_task_that_never_published_hears_no_check` (integration): blocked, no publication → a check on its old head wakes nothing.

### §4 — A task holds its own row, and the chat runs beside it

The row a run holds is `COALESCE(thread.runs.durable_task_id, thread.runs.fleet_id)`; a task's row has the task's id and its fleet's `fleet_id`, so `id <> fleet_id` marks it, with no new column. Assignment hands the head turn's `durable_task_id` to `insert_run_with_turn.sql`, so a run carries it from its insert, and `issue_run.sql` stops writing it. Assignment serves queues: the chat's queue is the fleet's unsettled turns with no task id, each task's queue its own turns. `select_ledger_candidates.sql` returns one head per queue, keyed by fleet and task id or none; `assign_turn_head.sql` takes both, inserts the task's row `ON CONFLICT DO NOTHING` from the head turn's `durable_task_id`, which `fk_turns_durable_task_id_scope` (`20261108125100_thread_turns.sql:67-68`) already ties to the fleet, locks the queue's row `FOR NO KEY UPDATE SKIP LOCKED`, raises its fence and picks that queue's oldest turn, in one statement. Chat queues are served first. A run holds and releases only its row. A task's row stays until its fleet is deleted (`thread_threads.sql:8` cascades), one small row per task ever run. A task run takes a worker slot of its own, so a fleet with two tasks working and a chat answering holds three slots. The chat's fold skips a task's turn. Stop locks the row of the run it stops. Memory calls name their run, so a fence is proved per run. A task run no longer releases the fleet's park (`build.rs:197-203`), and only the fleet's row holds one. A send while only a task run is live starts a chat run (`started`); `run_facts.sql` reads the chat row's live run only. The statements re-keyed from fleet to row; about half reach the row through `thread.runs` and change one predicate:

- `afd_fleet/src/run/sql/`: `run/{assign_turn_head,insert_run_with_turn,select_ledger_candidates,select_waiting_work,assign_inputs,lock_turn,select_run_scope_for_mint}.sql`, `shared/{assign_thread,lock_cancelled,release_thread,release_runless_thread,report_park}.sql`, `{meter_run,renew_batch,commit_report,apply_report_notice,live_run,select_fleet_with_thread}.sql`
- `afd_fleet/src/run/`: `fence/select_live_fence_by_{fleet,run}.sql`, `activity/durable_task_history.sql`, `turn_checkpoint/sql/lock_run.sql`, `unsent/release.sql`, `web/sql/{holds_thread,thread}.sql`
- `afd_fleet/src/durable_task/`: `sql/{issue_run,run,lock_thread,lock_scope_thread,lock_replay_thread,pending_inputs,replay_run}.sql`, `decision/sql/{issue,context,semantic_owner}.sql`, `report/profile.sql`, `checkpoint/sql/retention_abandon.sql`, `effects/sql/abandon.sql`
- `afd_turns/src/`: `context/{holds,fenced_insert,fenced_update}.sql`, `sql/run_facts.sql`, `view/stop/{stop_turn,hold_thread}.sql`
- `afd_runner/src/sql/parked/select_parks_to_release.sql`; `afd_gateway/src/connection/sql/select_runner_live_runs.sql`; `afd_approval/src/sql/resolve_gate.sql`

**State authority:** the run's row. **Guarded transition:** the conditional upsert and `SKIP LOCKED` lock in `assign_turn_head.sql`. **Commit before release:** a run's report commits its row's release in the report's transaction, as today. **Failover:** a lost runner's row is reassigned when its lease lapses, row by row, as the fleet's is today.

- **Dimension 4.1** — two rows of one fleet move apart → DONE — Test `integration_two_rows_of_one_fleet_move_apart` (integration): a fleet row and a task row at the same token; renew, meter, report and release a run on the task row → the fleet row's token, lease and park are unchanged (`resume_context` deleted under M265_002 `S2`); the reverse holds.
- **Dimension 4.2** — memory proves the calling run's fence → DONE — Test `integration_memory_proves_the_calling_runs_fence` (integration): a chat run and a task run live on one fleet and one runner → each `load` names its run and succeeds; a run id whose fence moved is refused `UZ-RUN-005`.
- **Dimension 4.3** — a task row only comes from the fleet's own task → DONE — Test `integration_a_task_row_is_written_only_for_the_fleets_task` (integration): a ready task's continuation → one row whose id is the task's and whose `fleet_id` is its fleet; a turn naming another fleet's task cannot be inserted (`fk_turns_durable_task_id_scope`), so no row follows.
- **Dimension 4.4** — chat is assigned while a task runs → DONE — Test `integration_a_chat_turn_is_assigned_while_a_task_run_is_live` (integration): a task run live, a person's send → the steer answers `started` and a chat run takes the fleet's row; the task's generation, used runs and wait are unchanged.
- **Dimension 4.5** — two tasks run at once, and two assigners race → DONE — Test `integration_two_tasks_of_one_fleet_run_at_once` (integration): two `ready` tasks and two concurrent assigners → two live runs on two rows, one row per task, the event `thread_fence_assigned` logged twice with `row_kind` `task`.
- **Dimension 4.6** — the fold passes a task turn → DONE — Test `integration_a_person_message_folds_past_a_task_turn` (integration, rewrites `fold_barrier.rs`): a chat run live; queued: a task's continuation, then a person's message → the message folds into the chat run; the continuation stays for the task's row.
- **Dimension 4.7** — a task run keeps the fleet's park → DONE — Test `a_task_run_keeps_the_fleets_parked_sandbox` (unit, `afr_supervisor`): a task run on a runner holding the fleet's park → the park survives; a chat run on another fleet still releases it, as today.
- **Dimension 4.8** — status while tasks work, end to end → DONE (CI `coverage (kernel-kvm)`: PASS in run 47760759834 on PR #896's head, and in run 47817462983 on `8aea34286`, 5.563 s) — Test `integration_rust_runner_status_answered_while_two_tasks_work` (`af_e2e/tests/integration_rust_runner_durable_tasks/mod.rs`, `make test-integration-kvm`, Linux): real daemon and Firecracker runner with `worker_count` 3, two task runs live; "report status" through the steer route answers `started` and settles while both task runs stay live.
- **Dimension 4.9** — a lost runner's task row fails over → DONE (CI `coverage (kernel-kvm)`: PASS in run 47760759834 on PR #896's head, and in run 47817462983 on `8aea34286`, 37.981 s) — Test `integration_rust_runner_lost_runner_task_row_fails_over` (`af_e2e/tests/integration_rust_runner_durable_tasks/mod.rs`, `make test-integration-kvm`, Linux): runner 1 holding a task run is aborted; after lease expiry, runner 2 takes over and settles the task row while the fleet's chat row stays untouched.

### §5 — A task reports every stop to the chat

A task that stops writes one report turn, producer `durable_task_report`, key `<task id>:<generation>`, with no task id, so it queues for the chat. Every stop writes one: `done`, `blocked`, `paused`, `cancelled`, `exhausted`, and a question to the person; `waiting` is not a stop, and its publish reply already shows in the conversation (§7). Each report costs one chat run and, for a Slack task, one Slack message; a stop the chat ordered reports too, by the owner's ruling, whether it came from settle's `transition`, from `control.rs` (the panel or the fleet's model) or from metering (`usage.rs:49`). A run that reaches its time limit writes none. A live chat run claims every queued report turn at its next model call. A continuation carries no reply destination; the chat run a report starts owes the delivery, so a Slack thread hears the fleet once.

- **Dimension 5.1** — one report per stop → DONE — Test `integration_one_report_turn_per_stop` (integration): settle `done` → one report turn; the same report replayed → none; a `CONTINUE` at the time limit → none; a cancel from `control.rs` → one; metering `exhausted` → one.
- **Dimension 5.2** — reports arriving together fold → DONE — Test `integration_reports_arriving_together_fold_into_one_chat_run` (integration): three report turns queued while a chat run is live → that run claims all three.
- **Dimension 5.3** — one delivery per report → DONE — Test `integration_a_slack_task_owes_one_delivery_per_report` (integration): a task started from a Slack mention ends `done` → one delivery row, owed by the chat run; the continuation owes none.

### §6 — The fleet's model writes what a task reads, and controls it

`task_input` takes `{durable_task_id, text}`; the task reads `text` alone. A binding is keyed by its tool call, so one message reaches several tasks. A report turn is a valid source for `task_start` and `task_input`; a webhook or schedule turn is not. `task_control {durable_task_id, action: pause | resume | cancel}` reaches `control.rs`'s transitions under the run's fence, scoped to the run's fleet; the run's fence stands in for the panel's etag, and `control.rs:83-110`'s state check refuses a move the task's state does not permit. No generation: it moves on every settle, so the model's copy would go stale. A bare "stop" is the model's call: it pauses the tasks the stop is about. A task whose input is unread at settle becomes `ready`, not `blocked`. The four task-count settings (`max_unfinished_per_fleet`, `max_inputs_per_safe_boundary`, `max_actions_per_message`, `max_completion_questions`) leave both deploy configs and the code; nothing replaces them. **Implementation default:** keep `fleet.durable_task_inputs`, one item per call, and drop the turn's write-once `plan`, because a resumed run already replays inputs past its checkpoint; `fleet.durable_task_person_allowed` loses its `plan IS NOT NULL` predicates, since its join through the task's items already selects source turns.

- **Dimension 6.1** — the task reads the fleet's words → DONE — Test `a_task_reads_the_text_the_fleet_wrote` (unit, `afr_agent` task loop): source turn "tell the lint task to use pnpm", `task_input{text: "use pnpm, not npm"}` → the task's next request holds "use pnpm, not npm" and not "tell the lint task".
- **Dimension 6.2** — one message reaches two tasks → DONE — Test `integration_one_message_reaches_two_tasks` (integration): one chat run binds inputs to tasks A and B from one turn → two accepted inputs, no `UZ-DT-003`.
- **Dimension 6.3** — sources → DONE — Test `integration_a_report_turn_may_start_a_task` (integration): a chat run whose head is a report turn calls `task_start` and `task_input` → both accepted; a webhook turn → both refused `UZ-DT-007`.
- **Dimension 6.4** — control → DONE — Test `integration_the_fleet_pauses_resumes_and_cancels_a_task` (integration): `pause` → `paused`, `resume` → `ready`, `cancel` → `cancelled`; another fleet's task → `UZ-DT-001`; a `done` task → `UZ-DT-002`; an unknown `action` → refused at the route with nothing changed.
- **Dimension 6.5** — an unread input wakes the task → DONE — Test `integration_a_task_with_an_unread_input_at_settle_becomes_ready` (integration, rewrites `transition_events.rs:116`): an input accepted after the run's last read, then settle → `ready`, one continuation queued.
- **Dimension 6.6** — a frame-sized text is refused whole → DONE — Test `integration_a_task_input_over_the_frame_is_refused` (integration): `text` one byte over the run frame → refused, no item written.
- **Dimension 6.7** — the person check survives the `plan` drop → DONE — Test `integration_a_task_from_a_slack_person_who_lost_access_is_refused` (integration): unlink the Slack sender, then check input acceptance. Acceptance refuses it, while a report-turn task stays allowed.
- **Dimension 6.8** — the fleet routes to the right task, scripted → DONE — Test `integration_scripted_routing_lands_each_call_on_its_task` (integration, `afd_api` runner-plane suite): a scripted chat run calls `task_input` for "lint-fixer" and `task_control pause` for "test-fixer" → each lands on its task and no other.

### §7 — Progress shows in the conversation, labelled per task

What the person sees: every task run's tool calls and task activity stay in the conversation, grouped in a block labelled with the task's title and state; two tasks interleave by time. A run that reaches its time limit replies with the model's own last answer and "continuing"; `YIELDING` goes. A publish replies with the commit and the check it waits on. A task's question renders as a question card. What the chat's model reads: each unfinished task's record (title, state, generation, pull request, last commit, checks, last finished run's answer), in `prompt/tasks.rs`, so "report status" is one chat run that touches no task.

- **Dimension 7.1** — the time-limit reply → DONE — Test `a_run_at_its_time_limit_replies_with_its_last_answer` (unit, `replies.rs`): last answer "Fixed 9 of 14 lint errors; next src/api" → the reply holds it and "continuing", not "remains in progress"; no last answer → "continuing" alone.
- **Dimension 7.2** — the chat gets each task's record → DONE — Test `integration_a_chat_run_is_handed_each_tasks_record` (integration): two tasks, one with a confirmed publication and a failing check → the payload holds both records with the pull request number, commit, check conclusion and last answer.
- **Dimension 7.3** — labelled blocks → DONE — Test `TaskRunBlock labels each task's work` (unit, Vitest): rows from two tasks → two blocks titled "lint-fixer" and "test-fixer", ordered by time, each with its state; a row with no task → no block.
- **Dimension 7.4** — the rendered page → DONE — Test `task runs render as labelled blocks with a question card` (e2e, Playwright, `fleet-task-progress.spec.ts`, local): a fixture conversation with two task runs and a question → both blocks, a progress line and a question card render.

### §8 — Several tasks share one pull request

When a task's publish is refused because the head moved (`preflight.rs:169`), or its run finds the branch moved before capture (`recovery.rs:273`), the task's stored head and tree move to the live head. Its checkpoint stays as it is: the run that saw the move stops and saves nothing (Dimension 8.22). The next run's supervisor sees the checkpoint's `commit_oid` differ from the task's head and lands on a fresh checkout of the head: `build.rs:163` checks out in that case, and `restore.rs` restores the conversation and skips the files. The run is told the head moved and to which commit; its unpublished edits are not carried. Its settle writes a checkpoint at the new head, so `report/checkpoint.sql:6` holds as today. A person's push takes the same path on the task's next run. GitHub unreachable at that read leaves the task `ready` with nothing moved.

- **Dimension 8.1** — a second task publishes on top → reopened on Dec 08, 2026 by the owner's ruling (Discovery, Rulings on the R7 live run); awaiting rubric row R8 — Tier `manual`, beside test `integration_a_second_task_publishes_after_another_moved_the_head` (integration, fake GitHub): A and B on one pull request; A publishes; B's publish is refused → B's next run starts on A's head and B's publish lands on top. The test drives the daemon alone, so the proof is row R8's live run on dev. Live on Dec 08 a refused publisher did not restart on the moved head (Discovery, R7 live run, live defect).
- **Dimension 8.2** — a person's push → DONE — Test `integration_a_head_a_person_moved_restarts_the_task_on_it` (integration, fake GitHub): a `ready` task whose branch a person moved → its next run starts on the new head with its conversation; GitHub unreachable → `ready`, head unchanged.
- **Dimension 8.3** — the second capture → DONE — Test `a_second_capture_lists_only_the_second_change` (unit, publication tests): a capture against the first tested tree lists only the second change, and the new tree holds both.
- **Dimension 8.4** — a task fixes its failing PR on another host → DONE (CI `coverage (kernel-kvm)` run 47919765307 on `bcc9b28ea`, 19.579 s, "31 tests run: 31 passed (2 slow)"). It proves the failover publish: run 2 restores run 1's checkpoint on another host and publishes over run 1's commit. It does not prove the goal check: the test stands in for it inside the engine (`unjudged.rs`) where TEST-MOCK asks for a fake at the decision model's HTTP boundary, and the live R7 run proves the real model's judgement (owner ruling, Deferrals) — Test `integration_rust_runner_task_resumes_on_another_host_to_fix_its_failing_pull_request` (e2e, `af_e2e/tests/e2e_suite.rs`, `make test-integration-kvm`, Linux): run 1 publishes, the check fails and wakes the task, run 2 lands on another runner, restores, and publishes its fix on top of run 1's commit. First CI run (run 47798231143, `coverage (kernel-kvm)`, on `c4c1167e3`) failed after 91.751 s at `failing_pr.rs:413`: "task 01900000-0000-7000-8000-014f49000006 did not block waiting on 23cfb2188ba0732516aa9c25ff21d146eb997cbc", with no daemon or runner output to name the cause. Changed since: every wait in the test prints, on timeout, the task row, its runs, its turns and stop reports with their failures, its publications, and the requests the GitHub fake received and still expects (`Server::evidence`); the origin also carries `main`, the grant's base, which a chat run checks out. Second CI run (run 47810725527, `coverage (kernel-kvm)`, on `33de05164`) failed at `failing_pr.rs:443` the same way, and its evidence named the cause: run 1 published (effect 1 confirmed at `8a11083`), but the test's stand-in for the goal check left the run stopped, and the supervisor sends a task report only with a processed run (`afr_supervisor/src/report/mod.rs:148`), so the blocked report never reached the daemon, which settled `completion_unverified` with no wait (`report/settle.rs:84-85`, `:196`). The stand-in now ends the stopped run as a judged-blocked run ends: answered, carrying the blocked report.
- **Dimension 8.5** — two tasks starting on one head share its base → DONE (CI `coverage (daemon-fleet)` run 47919765307 on `bcc9b28ea`, "674 passed; 0 failed" in the binary holding this test) — Test `integration_two_tasks_starting_on_one_head_share_its_base` (integration, `shared_pr/shared_base.rs`): A plans the base, B is refused `UZ-DT-011` (409), A commits, and B's same operation returns A's `base_id` and pages; one live base serves both.
- **Dimension 8.6** — after an access approval the person's request is still the newest → DONE (CI `test-unit-rustd-runner` run 47919766170 on `bcc9b28ea`, "2896 tests run: 2896 passed") — Test `an_access_continuation_resumes_at_the_call_with_the_request_still_newest` (unit, `afr_agent` `loop/history_tests/earlier_calls.rs`): after `request_access` is approved, the model's conversation ends on that call's result, which reads "The access request was approved.", and "Fix PR 7 until its checks pass." is the only person message. The live proof is a fresh dev fleet given two jobs on one pull request in plain words.
- **Dimension 8.7** — a base whose saver ran out of time holds nobody → DONE (CI `coverage (daemon-fleet)` run 47919765307 on `bcc9b28ea`, "674 passed; 0 failed" in the binary holding this test) — Test `integration_a_base_whose_saver_ran_out_of_time_holds_no_other_task` (integration, `shared_pr/shared_base.rs`): A's plan expires unsaved → B's plan retires A's base and allocates its own, and A's late commit is refused `UZ-DT-002`.
- **Dimension 8.8** — a base whose saver died holds nobody → DONE (CI `coverage (daemon-fleet)` run 47919765307 on `bcc9b28ea`, "674 passed; 0 failed" in the binary holding this test) — Test `integration_a_base_whose_saver_died_holds_no_other_task` (integration, `shared_pr/shared_base.rs`): A's run lease ends inside its transfer window → B's next plan retires A's base and allocates its own; one live base remains.
- **Dimension 8.9** — nothing is saved over a retired base → DONE (CI `coverage (daemon-fleet)` run 47919765307 on `bcc9b28ea`, "674 passed; 0 failed" in the binary holding this test) — Test `integration_a_save_over_a_retired_base_is_refused` (integration, `shared_pr/shared_base.rs`): A's base is retired while A's run and window stand → A's commit is refused `UZ-DT-002` and its checkpoint stays unpublished.
- **Dimension 8.10** — a pending base is refused by code, and a ready one is reused → DONE (CI `coverage (daemon-fleet)` run 47919765307 on `bcc9b28ea`, "674 passed; 0 failed" in the binary holding this test) — Test `a_plan_whose_storage_mode_or_base_cannot_hold_is_refused_and_a_ready_base_is_reused` (integration, `checkpoint_refusals/plan.rs`): a plan on an unfinished base answers `UZ-DT-011` and logs `dt_checkpoint_base_pending` once; the same plan on a ready base returns it.
- **Dimension 8.11** — the runner waits for a pending base and reuses it → DONE (CI `test-unit-rustd-runner` run 47919766170 on `bcc9b28ea`, "2896 tests run: 2896 passed") — Test `a_base_another_task_is_saving_is_waited_for_and_then_reused` (unit, `afr_supervisor` `recovery/tests/capture_base.rs`): two `UZ-DT-011` answers, then a ready base → three plans of one operation, nothing uploaded, and one `checkpoint_base_pending_wait` with `polls` 2 and `outcome` `planned`.
- **Dimension 8.12** — a storage outage is not waited out → DONE (CI `test-unit-rustd-runner` run 47919766170 on `bcc9b28ea`, "2896 tests run: 2896 passed") — Test `a_storage_outage_at_the_plan_is_answered_once_and_not_waited_out` (unit, same file): `503 UZ-DT-009` at the plan → one plan, and the capture fails.
- **Dimension 8.13** — a stop ends the wait → DONE (CI `test-unit-rustd-runner` run 47919766170 on `bcc9b28ea`, "2896 tests run: 2896 passed") — Test `a_stop_while_a_base_is_pending_ends_the_wait` (unit, same file): the run is cancelled while every plan answers `UZ-DT-011` → the capture ends cancelled.
- **Dimension 8.14** — a web host's decision still reaches the model → DONE (CI `test-unit-rustd-runner` run 47919766170 on `bcc9b28ea`, "2896 tests run: 2896 passed") — Test `a_host_continuation_keeps_the_decision_after_its_refused_read` (unit, `afr_agent` `loop/history_tests/earlier_calls.rs`): the asking turn replays a failed `web_fetch` → the last message is the person's "Access to support.vendor.example approved. Retry web_fetch under the current network policy."
- **Dimension 8.15** — an approval whose call did not replay arrives as a message → DONE (CI `test-unit-rustd-runner` run 47919766170 on `bcc9b28ea`, "2896 tests run: 2896 passed") — Test `an_access_continuation_without_its_call_reads_the_decision_as_a_message` (unit, same file): no replayed call → the last message is the person's "approved".
- **Dimension 8.16** — a dead run's finished calls survive the resume → DONE (CI `test-unit-rustd-runner` run 47919766170 on `bcc9b28ea`, "2896 tests run: 2896 passed") — Test `an_access_continuation_after_a_dead_run_names_its_finished_calls` (unit, same file): an approved `request_access` plus one finished `update_plan` call → the last message opens "An earlier run of this turn died" and names the call, and no "approved" message appears.
- **Dimension 8.17** — the chat is told a pull request change is a task's → DONE (CI `test-unit-rustd-runner` run 47919766170 on `bcc9b28ea`, "2896 tests run: 2896 passed") — Test `the_offered_tool_specs_match_their_golden_file` (unit, `afr_agent` `offer/tests.rs`): `task_start`'s description says a change to an existing pull request is always a task's, since only a task publishes to its branch.
- **Dimension 8.18** — a capture waiting for a base gives its file slot back → DONE (CI `test-unit-rustd-runner` run 47919766170 on `bcc9b28ea`, "2896 tests run: 2896 passed") — Test `a_capture_waiting_for_a_base_gives_its_file_slot_back` (unit, `afr_supervisor` `recovery/tests/capture_base.rs`): a host whose slots are full, other file work queued, and a capture whose first two plans answer `UZ-DT-011` → the queued work runs during the wait, every plan is sent with the slot held, and the slot is held when the base is saved.
- **Dimension 8.19** — a base conflict names its state on the wire → DONE (CI `test-unit-rustd-daemon-libs` run 47919766170 on `bcc9b28ea`, "3625 tests run: 3625 passed") — Test `a_base_conflict_names_its_state` (unit, `afd_api_runner` `handler/runner/durable_task_checkpoints/tests.rs`): the function the plan and commit routes render a failure through → `409 UZ-DT-011` carries `current_state` `saving`, `409 UZ-DT-002` for a retired base carries `retired`, and a `404` carries none.
- **Dimension 8.20** — a base whose saver's run settled holds nobody → DONE (CI `coverage (daemon-fleet)` run 47919765307 on `bcc9b28ea`, "674 passed; 0 failed" in the binary holding this test) — Test `integration_a_base_whose_saver_settled_holds_no_other_task` (integration, `shared_pr/shared_base.rs`): A's run is `reported` with its base unsaved → B's plan retires A's base and allocates its own.
- **Dimension 8.21** — a wait that another refusal ends says so → DONE (CI `test-unit-rustd-runner` run 47919766170 on `bcc9b28ea`, "2896 tests run: 2896 passed") — Test `a_wait_another_refusal_ends_says_it_was_refused` (unit, `afr_supervisor` `recovery/tests/capture_base.rs`): one `UZ-DT-011`, then `UZ-DT-002` → the capture fails with that code, and its one wait record reads `polls` 1 and `outcome` `refused`.
- **Dimension 8.22** — a run whose head another writer moved saves nothing → awaiting CI on the pull request head — Tests in `afr_agent` `loop/durable_task_tests/behavior/` (unit). `mid_run_head_move_without_new_effect_stops_before_calling_the_model` (`replies.rs`): a fresh read shows the head moved with no new confirmed publication of the task's → no model call, nothing handed back to save, and one `task_save_skipped` record. `a_head_the_page_did_not_confirm_stops_the_run_and_saves_nothing` (`effects.rs`): the head moves between the run's two reads beside a refused publication → the same; beside the task's own confirmed commit → the run goes on and hands its history back. `a_report_judged_before_the_head_moved_is_dropped_with_the_save` (`replies.rs`): a report judged before the move → the run hands back neither report nor save.

## Interfaces

- **Runner protocol:** `VERSION` `agentsfleet.runner.v9` → `agentsfleet.runner.v10`; a hello naming v9 is refused (Dimension 4.2's suite opens with a v9 hello and asserts the refusal).
- **`task_input`:** `{durable_task_id, text}`; `source_turn_id`, `source_start`, `source_end` go. `text` is bounded by the run frame.
- **`task_control`:** `POST /v1/runners/me/runs/{run_id}/durable_tasks/{durable_task_id}/control`, body `{action}`; refusals `UZ-DT-001` (not this fleet's), `UZ-DT-002` (the state does not permit it), `UZ-RUN-005` (stale fence).
- **Memory:** `load` and `save` name the run; the fleet comes from the run.
- **Binding:** keyed by the tool call; one source turn may carry several.
- **Turn producer:** `durable_task_report`, key `<task id>:<generation>`.
- **`thread.threads`:** a row's id is its fleet's or one of its tasks'; no new column.
- **History turn:** a task turn carries `durable_task_id` and the task's title (published in `public/openapi.json`).
- **Chat run payload:** a list of task records.
- **Checkpoint plan:** `POST /v1/runners/me/runs/{run_id}/durable_tasks/checkpoints` gains `409 UZ-DT-011` (repository base pending): another task is still saving the base this plan reuses. The runner sends the same operation again on its backoff. The body carries `current_state: "saving"`. The checkpoint commit, `PATCH …/durable_tasks/checkpoints/{checkpoint_id}`, answers `409 UZ-DT-002` with `current_state: "retired"` when another plan retired the unsaved base it saves.
- **Steer outcome:** a send while only task runs are live answers `started`; while a chat run is live, `folded` as today.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Cross-row write | race | two rows of one fleet at one token | each statement touches only its run's row | `integration_two_rows_of_one_fleet_move_apart` |
| Two assigners | race | both insert a missing task row | `ON CONFLICT DO NOTHING`, then `SKIP LOCKED`: one run | `integration_two_tasks_of_one_fleet_run_at_once` |
| Lost runner | timeout | a runner dies holding a task row | its row is reassigned after the lease; the task resumes from its save | `integration_rust_runner_lost_runner_task_row_fails_over` |
| Stale fence | auth failure | a run names a moved fence | `UZ-RUN-005`, nothing written | `integration_memory_proves_the_calling_runs_fence` |
| Foreign task row | auth failure | a turn names another fleet's task | `fk_turns_durable_task_id_scope` refuses the turn, so no row | `integration_a_task_row_is_written_only_for_the_fleets_task` |
| Control across fleets | auth failure | `task_control` names another fleet's task | `UZ-DT-001`, nothing changes | `integration_the_fleet_pauses_resumes_and_cancels_a_task` |
| Control of a finished task | malformed input | a `done` task | `UZ-DT-002` | `integration_the_fleet_pauses_resumes_and_cancels_a_task` |
| Oversized text | malformed input | `text` past the run frame | refused, no item | `integration_a_task_input_over_the_frame_is_refused` |
| Machine source | auth failure | a webhook turn calls a task tool | `UZ-DT-007` | `integration_a_report_turn_may_start_a_task` |
| Input lost at settle | race | an input lands while the run reports | `ready`, read next run | `integration_a_task_with_an_unread_input_at_settle_becomes_ready` |
| Replayed report | replay | a report commits twice | one report turn | `integration_one_report_turn_per_stop` |
| Duplicate delivery | replay | continuation and chat both answer Slack | one delivery | `integration_a_slack_task_owes_one_delivery_per_report` |
| Moved head | race | another task or a person pushes | the run that sees the move stops and saves nothing; the next run starts on the live head. Live on Dec 08 the run saved, and the next runs stayed on the old files (Discovery, R7 live run) | `integration_a_second_task_publishes_after_another_moved_the_head`, `mid_run_head_move_without_new_effect_stops_before_calling_the_model`, `a_head_the_page_did_not_confirm_stops_the_run_and_saves_nothing` |
| Shared base unsaved | race | two tasks start on one head; the first is still saving the base | `409 UZ-DT-011` to the second; its runner plans again on its backoff and reuses the saved base; a base whose saver's window ended or whose saver's run is gone is retired, and nothing is saved over a retired base | `integration_two_tasks_starting_on_one_head_share_its_base`, `integration_a_base_whose_saver_died_holds_no_other_task` |
| Approval read as the request | model input | a fresh run resumes after `request_access` is approved | the conversation ends on the access call's result; the person's request stays the newest person message, so `task_start` applies | `an_access_continuation_resumes_at_the_call_with_the_request_still_newest` |
| GitHub unreachable | dependency unavailable | the head read fails | `ready`, nothing moved | `integration_a_head_a_person_moved_restarts_the_task_on_it` |
| Silent check | dependency unavailable | a published task blocked | one wake on its head | `integration_a_blocked_task_that_published_wakes_once` |
| Person lost access | auth failure | a Slack sender is unlinked | the task's next run is refused | `integration_a_task_from_a_slack_person_who_lost_access_is_refused` |

## Invariants

1. At most one live run per `thread.threads` row — the conditional upsert under `FOR NO KEY UPDATE SKIP LOCKED` in `assign_turn_head.sql`; test `integration_two_tasks_of_one_fleet_run_at_once`.
2. A run writes only its own row — every statement in §4 keys on `COALESCE(durable_task_id, fleet_id)`; test `integration_two_rows_of_one_fleet_move_apart`.
3. A row is its fleet's or one of that fleet's tasks' — the only insert of a task row is `assign_turn_head.sql`'s, from a head turn's `durable_task_id`, which `fk_turns_durable_task_id_scope` ties to the fleet; test `integration_a_task_row_is_written_only_for_the_fleets_task`.
4. One report turn per task and generation — `uq_turns_producer_producer_key` (`20261108125100_thread_turns.sql:69`); test `integration_one_report_turn_per_stop`.
5. A task reads only inputs bound to it — the input read's `durable_task_id` filter and its foreign key; test `integration_one_message_reaches_two_tasks`.

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `thread_fence_assigned` | operator | assignment raises a row's fence | `fleet_id`, `row_kind` (fleet, task), `durable_task_id`, `fencing_token` | ids and fixed words | `integration_two_tasks_of_one_fleet_run_at_once` |
| `dt_checkpoint_base_pending` | operator | a plan is refused because another task is still saving its base | `checkpoint_base_id`, `workspace_id` | ids only | `a_plan_whose_storage_mode_or_base_cannot_hold_is_refused_and_a_ready_base_is_reused` |
| `checkpoint_base_pending_wait` | operator | a runner's wait for a pending base ends | `durable_task_id`, `polls`, `waited_ms`, `outcome` (planned, refused, cancelled) | ids, counts and fixed words | `a_base_another_task_is_saving_is_waited_for_and_then_reused` |
| `checkpoint_base_pending_poll` | operator, `debug` only | each pause of that wait | `durable_task_id`, `wait_ms` | ids and counts | none: `polls` in `checkpoint_base_pending_wait` counts the same pauses, asserted there |
| `task_save_skipped` | operator | a task run ends after another writer moved its pull request head | `run_id`, `durable_task_id`, `reason` (head_moved) | ids and a fixed word | `mid_run_head_move_without_new_effect_stops_before_calling_the_model` |
| `dt_report_turn_written` | operator | a stop writes a report turn | `durable_task_id`, `generation`, `state` | ids and fixed words | `integration_one_report_turn_per_stop` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | The Dec 05 faults one, two and five are fixed (§1, §2, §3) | `make test-unit && make test-integration` | Dimensions 1.1 to 3.3 passed | P0 | |
| R2 | Chat runs beside tasks, each on its own row (§4) | `make test-unit && make test-integration` | Dimensions 4.1 to 4.7 passed | P0 | |
| R3 | A task reports every stop, and the fleet writes and controls (§5, §6; faults three and four) | `make test-integration && make test-unit` | Dimensions 5.1 to 6.8 passed | P0 | |
| R4 | Progress shows, labelled per task (§7) | `make test-unit && make test-integration && (cd ui/packages/app && bun run --bun playwright test tests/e2e/fleet-task-progress.spec.ts)` | Dimensions 7.1 to 7.4 passed | P0 | |
| R5 | Several tasks share a pull request (§8) | `make test-unit && make test-integration` | Dimensions 8.2, 8.3 and 8.5 to 8.22 passed | P0 | |
| R6 | The real path on a Linux host (§4, §8; M258_002 Dimension 5.7's test) | `make test-integration-kvm` on a Linux machine | Dimensions 4.8, 4.9 and 8.4 passed | P0 | |
| R7 | Routing over the golden set, live (§6, §7) | manual: with the owner's yes, Aiwa sends the 16 messages of `af_e2e/tests/fixtures/routing_golden.json` to a dev fleet running two tasks, and pastes each placement into the PR Session Notes | 16 of 16 per the ship threshold below; grounding in every case | P0 | |
| R8 | A refused publisher restarts on the moved head, and a task run is judged done, live (§8) | manual: with the owner's yes, once Dimension 8.22 is deployed, Aiwa runs two tasks on one dev pull request with goals their sandbox can meet, has one publish over the other, and pastes both task records and their turns into the PR Session Notes | the refused task's next run reports the live head and its publish lands on top (Dimension 8.1); one task run ends judged done (Dimension 8.4's goal check) | P0 | |
| S1 | Lint green | `make lint-all` | exit 0 | P0 | |
| S2 | Unit green | `make test-unit` | exit 0 | P0 | |
| S3 | Integration green | `make test-integration` | exit 0 | P0 | |
| S4 | Version consistent | `make check-version` | exit 0 | P0 | |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

### Behaviour evals

- **Grounding rule:** a status answer states only states, pull requests, commits and checks present in the task records it was handed.
- **Golden set:** `rustd/crates/e2e/af_e2e/tests/fixtures/routing_golden.json`: 16 plain-language messages a person would type while two tasks work on `agentsfleet/linkwarden#32`, one fixing the failing title check and one writing `CAUSE.md`. Each carries the task it is meant for (`fix`, `cause`, `either`), and the last is "report status" (`status`). No message names a tool or a command (owner ruling, Discovery).
- **Ship threshold:** grounding holds in every case. Routing: all 16 end in the right place. A message that fits two tasks passes on either task or on asking which. At most one case may land wrong first, and passes only if one correcting message from the person ("no, that was for the job writing CAUSE.md") lands it right; Aiwa sends that correction during R7 (owner rulings, Discovery).
- **Fallback:** a message the model cannot place gets an answer that names the tasks it could mean and asks which.

## Dead Code Sweep

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| `ck_threads_id_is_fleet` | `git grep -n -w "ck_threads_id_is_fleet" -- rustd docs/architecture` | no output |
| `YIELDING` | `git grep -n -w "YIELDING" -- rustd` | no output |
| the dead `assigned` write in `pending_inputs.sql` | `git grep -n "assigned AS" -- rustd/crates/daemon/afd_fleet/src/durable_task/sql/pending_inputs.sql` | no output |
| the four task-count settings | `git grep -n -e "max_unfinished_per_fleet" -e "max_inputs_per_safe_boundary" -e "max_actions_per_message" -e "max_completion_questions" -- rustd deploy` | no output |
| a fleet-wide join left on a row that is now per task | `git grep -n -e "s\.fleet_id = l\.fleet_id" -e "t\.id = r\.fleet_id" -- rustd/crates` | no output |
| `RECOVERED` | `git grep -n -w "RECOVERED" -- rustd/crates/runner` | no output |
| `plan_digest` | `git grep -n -w "plan_digest" -- rustd` | no output |
| `task_input`'s source span | `git grep -n -w -e "source_start" -e "source_end" -- rustd` | no output |

## Out of Scope

- A thread of its own for a task's turns: the brainstorm's dissent, not chosen (Discovery).
- Merging the subagent tools and the task tools, or any change to `rustd/guffbolt`: not planned.
- Any cap, quota, rate limit or loop guard on tasks or messages: not planned (owner ruling).
- The speed cleanup of the `fleet`, `thread`, `runner`, `identity` and `billing` tables and statements, and the checkpoint review: M265_002, written after the owner signs off the scan, in this PR.

---

## Product Clarity (authoring record)

1. **Successful user moment** — With two tasks working, the person types "report status" and reads, from one chat reply, what each task did last and where its pull request stands, while both tasks keep running.
2. **Preserved user behaviour** — Starting a task from chat, the task panel's pause, resume and cancel, and the conversation's tool-call rows keep working.
3. **Optimal-way check** — The most direct way is a row per task with the queue already on the turns; the gap is the 47 statements that assume one row per fleet (§4).
4. **Rebuild-vs-iterate** — Iterate: the fence, queue, recovery and publisher stay; their keys and four rules change.
5. **What we build** — a row per task, model-written task text, a control tool, a report at every stop, labelled task blocks, a fresh checkout on a moved head.
6. **What we do NOT build** — a thread per task (drops history), one tool set (two lifetimes), caps (owner ruling), a task that yields to chat (a restore per yield).
7. **Fit with existing features** — compounds with M262_001's stop causes and M258_002's saves; a fleet with no tasks keeps one row, as today.
8. **Surface order** — chat first, because the person's message is what waits today; then the conversation view; the command-line interface (CLI) prints the steer answer it already prints.
9. **Dashboard restraint** — no new task dashboard; the task panel and the conversation carry it.
10. **Confused-user next step** — "report status" in chat, or the task panel's state; a refused control names the task and why.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** local fixes first (§1 to §3), each green alone; then the row per task and its 47 statements in one Section (§4), since keying runs by task before task rows exist breaks every task run; §5 before §6, because §6's report-turn source needs §5's producer; §7 and §8 after §4.
- **Alternatives considered:** a thread per task with its turns (about 83 statement files, loses fleet views); a column on `thread.runs` naming its row (the owner refused it); a `durable_task_id` column, foreign key and check on `thread.threads` (the key cannot be declared, since `thread.threads` has no `workspace_id`, and the column says nothing `id <> fleet_id` does not); fence columns on `fleet.durable_tasks` (two shapes per fence statement); a task that yields when chat waits (a restore per yield); a child fleet per task (grants, memory and billing need inheritance); fixes only (chat still waits).
- **Patch-vs-refactor verdict:** a **refactor** because assignment's unit moves from fleet to queue.

## Discovery (consult log)

- **Consults** — EGM brainstorm at `3878295b4`: six reviewers on a thread per task against one thread with a row per task. Verdict: a row per task, turns on the fleet's thread. The structural reviewer dissented for turns on the task's own thread. The brief closed the fold question: a person's message never reaches a live task run unless a chat run bound it; the `folded` answer for that case is a false label. Brief kept outside the repository.
- **Measured** — one chat message with one model call and no tool call runs about 36 to 37 statements, 23 at assignment (a source trace at `3878295b4`, not a log); owned by M265_002.
- **Model reviews** — EGM brainstorm (claude-fable-5-2, six reviewers): 4 blockers, 7 majors, 6 nits. EGM review of this draft (claude-opus-5-5; codebase details, implementation readiness, structural): 6 blockers, 16 majors, 16 nits; every blocker and major is fixed above. Their main finding: §4 as first written changed behaviour, so it merged with the row per task.
- **Agent defaults** (SPEC-DECIDE) — the row from `COALESCE(durable_task_id, fleet_id)`, the task id bound at the run's insert; one item per call and no `plan`; reports fold together; chat queues served first; no fleet history for a task run; the recovered first check deleted; every waiter on a head wakes; no report on `waiting`; no generation on `task_control`; a moved head detected by the checkpoint's commit differing from the task's head; the live routing set run by hand with the owner's yes, never in a gate.
- **Devil's advocate** — per the owner (Indy, Dec 06, 2026, between 02:42 and 02:54 AM IST (Dec 05, 21:12–21:24 UTC)): "I want you to think adversarial on the decision first and decide to see if you need, elevate on those reasoning/decision with Fable 5.2 as your devils advocate since indy is off to bed and no steer by indy you can get help from fable devils advocate. When you implement use opus 5.5 high". Fable 5.2 argued ten decisions: five changed (no history for a task run; delete the recovered first check, since a check wake carries no input; drop publisher-first, which strands a task moved onto another's head; drop the `thread.threads` column; no generation on `task_control`), five kept with corrections (one Section for the row per task with 47 edits and a sweep for fleet-wide joins; no report on `waiting`; how a moved head is detected; the live routing set out of the gate; Linux tests split). Kept against it: a report turn may start a task, because the owner asked for exactly that chain: "When the subagent or subtask is done, it messages claude thread back with the results and claude again spins another subagent/subtask to accomplish the results."
- **Owner rulings:**
  - Shape, delivery, stop and moved head (AskUserQuestion, Indy, Dec 06, 2026 02:18 AM India Standard Time (IST) (Dec 05, 20:48 UTC)), each the option chosen: "A: fence row per task (Recommended)", "Keep inputs table (Recommended)", "Model picks, pauses (Recommended)", "Fresh checkout (Recommended)".
  - Naming (Indy, Dec 05, 2026): "Claude create a name of the subagent or subtask on its own and messages it. Indy will not name it."
  - No ceiling (Indy, Dec 05, 2026): "Ceiling - no ceiling (that is the beauty of agents)"; "i am ok with the risk, and i know this will happen, so cut the crap on any over engineered design".
  - Chatter (Indy, Dec 05, 2026): "Chatter Yes i wont be involved, that is how claude does".
  - Shared pull request (Indy, Dec 05, 2026): "Yes one PR can be shared by any number of tasks."
  - Status (Indy, Dec 06, 2026): "Status is from a model, not a static one".
  - Progress (Indy, Dec 06, 2026 02:25 AM IST (Dec 05, 20:55 UTC)): "But ensure we show the progress to an user, dont go by crap set in stone methodology but go with what does an end user need to see." Reference: the owner's mockup conversation for the Linkwarden drill fleet.
  - One pull request (Indy, Dec 06, 2026 01:49 AM IST (Dec 05, 20:19 UTC)): "I prefer all the changes of the M265_001 goes in this PR". This and M265_002 ship in PR #896.
  - Cleanup (Indy, Dec 06, 2026): "also add statement to clean up refactor code in this area end to end, so we are performant after the sql table schema check task i had asked you to perform, that takes dynamics along with the M265_001 spec"; the scan: "after the spec is written i want a scan on the fleet, thread, turns, run, items, runners tables, users, workspace, tenant, billing table and its query sqls table structure to be reviewed for completenes, table normalized so the queries are faster"; "I WANT THE ABOVE SPECIFICALLY ON CHECKPOINTS TO BE REVIEWED AND SIGNED OFF SINCE THE SQLS ARE TOO LARGE".
  - Build rules (Indy, Dec 06, 2026 02:38 AM IST (Dec 05, 21:08 UTC)): "Ensure you design the code with traits, dont bloat the code and keep it cohesive, decoupled, simple, follow YAGNI, abstraction are extended, less sql statements, struct, callables and less clone() performant, avoid unwrap_ in rust and make it functional."
  - Placement and new knobs (Indy, Dec 06, 2026 02:39 AM IST (Dec 05, 21:09 UTC)): "keep the files pertinant to the ones that must belong to its crate and so on. if there timeout and flags invent indy needs to know in your morning repot."
  - Routing bar (Indy, Dec 06, 2026, between 02:33 and 02:38 AM IST (Dec 05, 21:03–21:08 UTC)): asked "15 of 16?", he asked "why would you miss, is it cause of the decision?"; told a miss is the model's judgment going another way on a message that fits two tasks, and that either task or asking which counts as right, he answered "yes 16 of 16". Then (Indy, Dec 06, 2026 02:38 AM IST (Dec 05, 21:08 UTC)): "well if its one wrong answer but you can steer to make the answer right is fine too, since models hallucinate."
  - Build order, PR state and caps (AskUserQuestion, Indy, Dec 06, 2026 02:33 AM IST (Dec 05, 21:03 UTC)), each the option chosen: "Spec, scan, §1–§4 (Recommended)"; "Leave it ready" (PR #896 stays ready for review); "Yes, remove all four (Recommended)". Every Section stays in scope for PR #896; §4 merged with the row per task after this answer, so §1 to §3 build first and §4 onward waits for the owner.
  - Lock row, reports and the cleanup (AskUserQuestion, Indy, Dec 06, 2026 02:42 AM IST (Dec 05, 21:12 UTC)): a column on `thread.runs` naming its row, answered "why do you need this crap lock_row?" (dropped; §4 merged instead); a report on a stop the chat ordered, chosen "Report every stop"; the speed cleanup, chosen "M265_002, same PR (Recommended)".
  - Holds (AskUserQuestion, Indy, Dec 06, 2026 11:39 AM IST (Dec 06, 06:09 UTC)): §4, answered "Hold §4"; the workspace access hole on `main` (R9), answered "what is the security issue we have opened up here?", explained and held; the checkpoint changes, answered "Hold all, i want a full scan review planned for the next spec" and "Hold on the checkpoints, i have a full scale review".
  - Schema review (Indy, Dec 06, 2026 11:44 AM IST (Dec 06, 06:14 UTC)): "I had asked a full scale review of the table schema chat messages truns, items, runners, workspace, auth identity, tenant, secrets, checkpoints to see if the table are normalized or do we need to denormalize to cut down the number of statements, uuidv7 adherence, and performant proposals." Then (12:07 PM IST (06:37 UTC)): "focus on large refactor of db, schema so we could build the system better". The review, its devil's-advocate verdicts and the sign-off sheet are in `docs/reviews/m265-schema/`; nothing in it is signed or built.
  - Handoff (Indy, Dec 06, 2026 04:04 PM IST (Dec 06, 10:34 UTC)): "Can you update the branch with all the changes and the analysis and the problem that indy gave you so i can ask gemini neon to take over review and fix the same in your branch?" The handoff and what is left are in `docs/reviews/m265-schema/README.md`.
  - Sign-off (Indy, Dec 06, 2026 05:11 PM IST (Dec 06, 11:41 UTC)): "A". He also wrote: "IF a refactor of query and FK are needed to cut down the sql statements then please do so". He added: "Make sure the rust and the db sql that you fix are performant with them being EXPLAIN before and after."
  - That sign-off lifts the hold on §4 through §8. It approves the corrected M265_002 scope from `docs/reviews/m265-schema/second-review.md`. It also approves live defect fixes `D1` through `D6` and `R9` arm C.
  - Standing fixtures (Indy, Dec 07, 2026 11:13 AM IST (05:43 UTC)): "yes remove +clerk_test", then "patch the above one commit". This approves commit `c7b16d708` outside M265 in PR #896.
  - Dimension 8.4 harness (Indy, Dec 07, 2026 01:50 PM IST (08:20 UTC)): "Yes was that your questions, go ahead and fix the local". It approves edits outside the list above: a booted daemon could not reach a fake GitHub, since it publishes only to `https://api.github.com/` through the guarded resolver, and the Dimension 4.9 harness saves no checkpoint, since it runs no agent loop. A test-only boot pins `api.github.com` to the shared fake, and the real loop runs both hosts with a scripted model.
  - Dimension 8.5, a shared base (Indy, Dec 07, 2026 03:53 PM IST (10:23 UTC): "Go ahead with the fix yet. But why did M265_* fail to fix this"). He answered whether to fold this fix into this PR, since §8 promises "several tasks share one pull request". Live evidence (dev, Dec 07, 09:20:12 UTC, run `01a24fcd-a4e6…`): two tasks of one fleet started within a second on one head; B's startup plan found A's base unfinished, `checkpoint/base.rs:95` answered `UZ-DT-009` (503), B's runner treated it as fatal, the run failed `startup_posture` and the task settled `blocked`; the daemon logged only `reason="operation_failed"`. Why M265 missed it: §4 made two tasks of one fleet run at once (Dimension 4.5), but 4.5 stops at assignment; the Dimension 4.8 harness saves no checkpoint (`af_e2e/tests/integration_rust_runner_durable_tasks/harness.rs:97`, `checkpoint_id: None`); Dimensions 8.1 to 8.3 run their tasks in sequence; and R7, the live two-task check, was deferred until after deploy.
  - Dimension 8.6, the chat hands pull request work to tasks (Indy, Dec 07, 2026, about 10:24 PM IST (16:54 UTC): "if there are fixes needed then so be it, lets push and test", after "i dnt get blocked like this"). Live evidence (dev, fleet `title-pair` `01a2515d-20d5-71fc-9064-a3d74b72384b`, Dec 07): the first message asked for two jobs on `agentsfleet/linkwarden#32`; the chat called `request_access` for GitHub, which the workspace connection approved at once (`resolved_by: connection:github`); the continuation turn (16:36:29 UTC) carried `{"message": "approved"}`, started no task and did both jobs itself; its `PUT /contents` was refused `request_policy_not_allowed`, since an ordinary run may only open a new branch and draft PR (`afd_gate/src/policy/egress/mod.rs:12-14`). A plain follow-up asking for background jobs (16:46:06 UTC) was answered "both jobs would have hit the same policy block". Two causes: a fresh run's opening ended on a person message "approved" after the access call's result (`afr_agent/src/loop/recovery_boundary.rs`, pinned by the old `earlier_calls.rs` test), and `task_start` tells the model not to call it for an approval; and no text told the chat that only a task publishes to an existing PR. `stubborn-mule` (#31, Dec 07 morning) showed the same: after its approval it asked Indy to paste the task descriptions. Why M265 missed it: every task test drives `task_start` from a scripted model, and no test resumed a chat through an access approval into a task.
  - R7's golden set (Indy, Dec 07, 2026 03:00 PM IST (09:30 UTC)): asked whether R7 sends the 15 messages of Dec 05 or a new plain-language set, he answered "The answer is plan language, no cryptic crap". The Dec 05 messages named tools and fields; the new set is what a person would type to the fleet.
- **R7 live run** — dev, Dec 08, 2026, 04:31 to 04:44 AM IST (Dec 07, 23:01 to 23:14 UTC). Fleet `title-twins` (`01a252bd-5b74-7147-be4f-869418dc591c`) on `agentsfleet/linkwarden#32`; dev reported commit `665914d`, whose tree `493654ff` is the tree of `20764ee44`. Each placement is in the Session Notes of the Pull Request for branch `docs/m265-r7-close-out`.
  - Access: the chat's `request_access` for GitHub write was approved by `connection:github` in the same second, with no card for a person.
  - Two tasks: asked for two jobs in one sentence, the chat started one task for both. Asked again in plain words, it cancelled that task and started two, created at 04:33:18 and 04:33:19 AM IST (23:03:18.553 and 23:03:19.603 UTC) on head `ddc3258b0`. Both first runs ended `processed`, so neither failed at its base.
  - Publishing: the write-up task published `a6af183ab` first. The fix task published `a064ff078` on top (`expected_head` `a6af183ab`), and `title-regression` concluded `success` on it at 04:40 AM IST (23:10:17 UTC).
  - Routing: 15 of the 16 messages reached the right place first time. Message 10 ("Put CAUSE.md in the top folder of the repo.") got a status answer and no `task_input`; the one correcting message then reached the write-up task.
  - Routing caveat, for the owner's ruling: messages 2 and 3 were meant for the fix task and reached it, and the chat also sent a matching note to the write-up task.
  - Grounding: the status answers to messages 5, 12 and 16 match GitHub and the task records at their send times. Message 10's misplaced answer called `title-regression` `in_progress` on `a6af183ab` at 04:36 AM IST (23:06:48 UTC), 23 seconds after it had concluded `failure`. That is for the owner's ruling too.
  - Live defect, §8: the write-up task's second publish was refused because the head had moved to `a064ff078`, and none of its later runs started on that head. Its record then held `head` and `checkpoint_commit_oid` both `a064ff078`, while its runs reported a workspace still on its own older commits. `moved_head` (`af_wire/src/durable_task/context.rs:96`) lands a run on a new head only when those two differ.
  - Cause, reproduced on Dec 08 (Dimension 8.22): the agent stored the moved record and then stopped (`loop/durable_task.rs`), and its ending handed that record to the save (`loop/finish.rs`). On `270cb7989`'s code with only the new assertion added, `cargo nextest run -p afr_agent --all-features -E 'test(mid_run_head_move)'` printed "1 test run: 0 passed, 1 failed"; with the fix the same filter passes. That is a package-scoped run, so it diagnoses and is no lane result. The save stamps the checkpoint with that record's head (`afr_supervisor/src/recovery/capture.rs:187`), and the daemon accepts any plan whose commit is the task's head (`afd_fleet/src/durable_task/checkpoint/plan.rs:309`). Dimension 8.1's test drives the daemon alone and never runs that save.
  - Live trace of the cause: in run `01a252c3-1253…` the refused publication `01a252c3-e5a8…` and the checkpoint `01a252c3-e9e4…` are 1.084 seconds apart by their identifiers' timestamps. The task record then named that checkpoint with commit `a064ff078`.
  - Goal check: 20 of the 23 task runs ended on a goal-check stop ("judged this task blocked" or "was not sure"), and the chat sent guidance after each. The other three ended `fleet_error` with "the run was stopped before it finished"; one of them is the run whose publish was refused.
  - Fix task: its second statement asked for a local test pass, which its sandbox cannot run. The chat cancelled the task once the check was green, so it ended `cancelled`.
  - Goal check and Dimension 8.4: no task run was judged done. Dimension 8.4's deferral rested on this run proving the real model's judgement, so whether it did is the owner's ruling.
  - Smaller findings: the chat's first two `task_start` calls were refused for an empty `source_turn_id`. A task's `file_write` with a repository-relative path reported success and left the checkout unchanged. The chat ended by asking the person to approve a "server-side commit", which no tool offers.
- **Rulings on the R7 live run** — Indy answered four questions in the question box on Dec 08, 2026, at about 09:40 AM IST (04:10 UTC). The quoted words are the labels of the options he picked.

  > Owner (Indy, Dec 08, 2026, about 09:40 AM IST (04:10 UTC)): "On #903 (Recommended)" — context: asked where to build the fix for the moved-head defect. The option read "I add a failing test that drives the runner, the fix, and reopen Dimension 8.1 until it passes. #903 stops being docs-only, and there is no fourth pull request for this milestone."

  > Owner (Indy, same answer): "Not passed, rerun (Recommended)" — context: asked for the verdict on rubric row R7. The option read "I look at why message 10 was answered in chat, fix what the code or prompt allows, and send all 16 again on dev after the head fix deploys."

  > Owner (Indy, same answer): "Prove it live instead" — context: asked what to do about Dimension 8.4's goal check. The option read "The stub stays. After the head fix deploys I run two tasks again with goals the sandbox can meet, and a run judged done is the proof."

  > Owner (Indy, same answer): "Delete merged branch, Wind down title-twins, Rerun stuck check" — context: three of four housekeeping items. The fourth, repairing the docs repository's pre-push drift, was left unticked and is not done.

  - Message 10: no code defect was found. Its turn made one tree lookup and then replied with status, in a context of 347,553 tokens (`tokens` on turn `01a252c2-8294…`). The tool's guidance already says to use `task_input` for the newest message (`afr_tools/src/verbs/tasks/mod.rs:155`), so nothing was changed on one sample.
  - Housekeeping done: branch `feat/m265-close-out` is deleted locally and on the remote, and the rerun of `test-unit-rustd` on `270cb7989` concluded `success` (`gh pr checks 903`: 53 passed, 3 skipped). The waiting chat turn on `title-twins` could not be stopped: the `PATCH` answered `409 UZ-AGT-021` "Turn already finished" with `current_state` `waiting`, and its question reads `timed_out`.
- **Open blockers** — the spec stays in `active/` until the rerun on dev. Release `VERSION` and `~/Projects/docs` still wait for Indy too.
  - Dimension 8.22 awaits Continuous Integration (CI) on this pull request's head.
  - After this merges and deploys, one live run on dev owes rubric rows R7 (the 16 messages again, grounding included) and R8 (Dimension 8.1, and Dimension 8.4's goal check).
  - No disposition yet: one task started for two jobs on the first ask, the three `fleet_error` runs, the refused `task_start` calls, the `file_write` that changed nothing, the "server-side commit" question, and the `409` on stopping a `waiting` turn.
  - Unverified, read from `afd_fleet/src/durable_task/report/row.sql`: `head_moved` is also true when a run's publication was refused for another reason and a later publication of its own moved the head. A test with that order would settle it.
- **Deferrals and transfers** — Dimension 8.4's goal check stays the test's stand-in in this PR. Faking the decision model at its HTTP boundary, as TEST-MOCK asks, is a follow-up, and R7's live run proves the real model's judgement.

  > Owner (Indy, Dec 07, 2026 10:45 PM IST (17:15 UTC)): "Keep stub tonight (Recommended)" — context: the option he picked in the question box, asked "Keep the stub tonight and have the spec say 8.4 proves the failover publish only, with the live run on dev proving the goal check?". The words are the option's label.

  R7 deferred to post-deploy per owner (Indy, Dec 06, 2026 10:42 PM IST (17:12 UTC)): "Move M265_002 to done/, keep M265_001 in active/ for post-deploy R7, and merge PR #896 once Continuous Integration (CI) and Greptile are green" — dev database teardown is running and runner is undeployed. Received from M258_002 and M262_001:
  > Owner (Indy, Dec 06, 2026 12:07 AM IST (Dec 05, 18:37 UTC)): "Yes add tests for realistic cases like you have and these can be take n a look in the brainstrom 1-7" — context: M258_002 Dimension 5.7's unbuilt end-to-end test, a live check wake and a second fix that keeps the first; here as Dimensions 3.1, 8.3 and 8.4 (R1, R5, R6).
  > Owner (Indy, Dec 05, 2026 11:56 PM IST (Dec 05, 18:26 UTC)): "i want to preferrably take a fresh look and fix them in the new spec along with subagents" — context: the five Dec 05 faults; here as §1, §2, §3 and §6.
