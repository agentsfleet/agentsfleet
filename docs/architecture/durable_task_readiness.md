---
type: explanation
audience: contributor
verified: 2027-01-02
executable: false
---

# Durable task readiness and the completion decision

**[Option A](#decision-and-rollout) starts with the [changes in this branch](#changes-in-this-branch).**
[Follow a task before and after the change](#one-task-before-and-after). The next readiness decision needs a matched hosted run.
Keep pull request (PR) decisions under human review until the verifier knows every required check.

```text
Baseline   model writes criteria -> model scores evidence -> runner reports -> daemon settles
Proposed   owner sets requirements -> worker offers result -> verifiers check -> daemon settles
```

## What it is

The development soak ran 252 waves, with 146 on `0.695.0` and 106 on `0.705.0`.
The [deployment diff](https://github.com/agentsfleet/agentsfleet/compare/c9a85ed456...c681b43a1a) changes no Rust logic.
Source lines refer to [c681b43a1a](https://github.com/agentsfleet/agentsfleet/tree/c681b43a1abb68d68148d5445845562ec7403ae7) unless marked otherwise.

**The false-block rate is unknown.** The harvest counts 176 blocked tasks alongside 669 durable workload admissions.
All 669 initial turns processed, and the receipts do not link each task to its admitting turn.

| Workload | Admissions | Blocked tasks | Paused tasks |
|---|---:|---:|---:|
| Compute and checkpoint | 577 | 149 | 5 |
| Gate and resume | 15 | 4 | 0 |
| Scheduled memory | 77 | 23 | 0 |
| **Total** | **669** | **176** | **5** |

Dividing the two totals gives 26.3%. Only ten blocked tasks from two compute fleets appear individually.
Classifying a false stop requires the original objective, independent evidence and a decision for the same task at that stop.

Across 100 fleets, the seven workload rows sum to 4,037 turns and 1,508 admissions.
They account for 1,347 processed admissions and 161 cancellations.
The wave summary reports 1,679 admissions, leaving 171 unexplained.

### Findings

I checked all eight redacted files against the readiness ledgers and the code.
The soak ran for 3.59 hours. Four-hour counters cover a wider window and include 4,956 run acquisitions.

| Finding | Verdict | Evidence and consequence |
|---|---|---|
| AF-R695-03 · completion | **Refined** | The harvest counts 1,097 unmet checks, 34 unavailable checks and 431 `task_goal_no_progress_escalated` events. The counters lack task identifiers. The ledger reports a later E.1 block, but the saved snapshot still says `running`. [`mod.rs:119–149`][tools-verbs-tasks-mod-rs-119] lets the model write `task_start` criteria. [`statement.rs:16–37`][wire-durable-task-statement-rs-16] checks shape, allowing circular questions such as “Is the task finished?” The ledger’s scores of 0.86–0.89 miss the [local profile’s 0.95](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/deploy/local/bootstrap-decision.ts#L25). A second matching unmet set can block even after useful work. See [`durable_task.rs:300–318`][agent-loop-durable-task-rs-300]. |
| AF-R695-01 · links | **Refined** | The ledger reports success with `alpha.txt` and a generic save error on the absolute target. Capture rejects `/workspace/report/alpha.txt` before upload via [`layout.rs:82–89`][supervisor-recovery-layout-rs-82] and [`manifest.rs:304–310`][wire-durable-task-checkpoint-manifest-rs-304]. The cited [`files.rs:172–185`][supervisor-recovery-files-rs-172] also rejects it on restore. Changing that guard alone leaves capture broken. |
| AF-R695-04 · human gates | **Confirmed** for the history mismatch | The `ask_user` turn keeps `waiting` in `GET /turns` via [`select_fleet_page.sql:1–27`][turns-view-history-statement-select-fleet-page-sql-1]. Its approval can be answered and its continuation processed. [`TurnsList.tsx:61–67`][ui-components-domain-turns-TurnsList-tsx-61] shows amber and [`turn-summary.ts:258`][ui-lib-turns-turn-summary-ts-258] says “Waiting for reply”. Five distinct gates for one fleet had the same submitted answer. Identical questions, nine generations and its final block remain unverified. |
| AF-R695-05 · extracts | **Refined** | Four-hour metrics estimate 2.019 server errors on `POST /v1/runners/me/runs/{run_id}/extracts`. The estimated 98,292.208 requests span all routes. The route denominator is missing. [`web.rs:58–104`][api-web-rs-58] handles a single-send web read. Page errors, invalid replies and reader outages can yield 502. Reservation or deadline failures can yield 503. See [`web.rs:41–74`][core-problem-web-rs-41]. Request traces could distinguish them. |
| AF-R695-06 · publication | **Refined** | The harvest counts 7,079 publications and eight `checkpoint_publication_failed` events. A failure rate per save needs save identifiers. Only the ledger splits failures into four [`UZ-INTERNAL-003`](https://docs.agentsfleet.net/api-reference/error-codes#UZ-INTERNAL-003), three [`UZ-DT-002`](https://docs.agentsfleet.net/api-reference/error-codes#UZ-DT-002) and one [`UZ-RUN-024`](https://docs.agentsfleet.net/api-reference/error-codes#UZ-RUN-024). Both sampled `fleet_error` turns lack error detail. One overlapped deployment. [Timeout and disconnect](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_supervisor/src/error/classify.rs#L206-L208) share [`UZ-RUN-024`](https://docs.agentsfleet.net/api-reference/error-codes#UZ-RUN-024). [`refusal.rs:54–59`][task-refusal-rs-54] also maps a retired base to stale state. [`mod.rs:165–187`][supervisor-downlink-mod-rs-165] separates retries from drain. Timing alone cannot establish a fence race. |
| AF-R695-02 · command-line interface (CLI) | **Refuted** for the missing lock | [`token-refresh.ts:34–36`][cli-commands-auth-token-refresh-ts-34] takes an [exclusive lock](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/cli/src/services/credentials.ts#L164-L172) and [rereads the session](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/cli/src/commands/auth/token-refresh.ts#L67-L87) on both revisions. A local empty-state check excluded a second holder, then allowed it after aging the lock by 31 seconds. [`state-lock.ts:98–105`][cli-lib-state-lock-ts-98] checks age before owner liveness. A [retry after an ambiguous response](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/cli/src/commands/auth/login-oauth-refresh.ts#L45-L76) also merits testing. Run `agentsfleet login` after a failed credential exchange. The cause of this [`UZ-AUTH-025`](https://docs.agentsfleet.net/api-reference/error-codes#UZ-AUTH-025) remains open. |
| AF-R665-06 · process and sibling gates | **Refined** | [`finish.rs:193–208`][agent-loop-finish-rs-193] deliberately closes processes at run end. [`recovery_notes.rs:48–65`][agent-loop-recovery-notes-rs-48] supplies restart context. A [denial can resume work](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_approval/src/inbox/resolve/mod.rs#L38-L49) while [only a grant lifts a restriction](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_approval/src/sql/resolve_gate.sql#L26-L53). [`fleet_approvals.sql:39–52`][db-20261108122600-fleet-approvals-sql-39] limits open resource cards, without identifying the same decision across resolved requests. |

### What the receipts establish

| Evidence | Direct observation | Limit |
|---|---|---|
| Active files and E.1 recovery | The same task listed six paths before restart and all six plus a 374-byte result afterward. Three downloads reported matching expected digests. The new file contained all three digest strings. One file’s digest fields match across the restart. | Both snapshots report matching byte ranges, rejected traversal and denied cross-fleet reads. The saved files remained readable after restart. Only the ledger reports a later block. |
| E.1 answer and steering | The hold lasted 753.1 seconds. The runner restarted in 11.81 seconds. The matching gate returned HTTP 200 and `answered`. The task snapshot says `running` at generation four. | The 3,472 ms restore comes from the ledger. Both the steering and GitHub authorization records say `accepted` and `started`. Neither records an outcome. |
| Gate journal | The journal records HTTP 200 for all 22 distinct gate submissions across 15 fleets. Eleven fleets had one submission each and three had two each. One had five over about 14 minutes. | The bucket also records 22 waiting turns. No identifiers connect those turns to the answers. The gate journal lacks questions and generations. |
| Key controls | H.9 records a processed turn, a bad key with HTTP 401 and a processed turn after reset. A separate API-key test recorded a running task and later no open task. | The good and bad examples used different fleets. The later empty list cannot prove successful completion. These records cannot establish the cause of the CLI refresh failure. |
| Runner events | Four-hour counters record 4,792 completed runs, 164 stops, 24 reconnect attempts and 15 recoveries. | A stream can retry several times. Subtracting counts cannot identify stranded streams or attribute a failed save to a disconnect. |

### One task before and after

Consider a request to generate a totals report, ask which input file to use and update an existing PR.
This example combines separate regression cases. The overnight files do not trace a single task through all these events.

1. **Create the task.** The fleet calls `task_start`. The daemon saves the goal, assigns a task thread and queues its first turn in `ready`.
   Previously a well-formed question such as “Is the task finished?” was enough to start.

   The tool now asks the worker to replace that question or indistinguishable yes and no answers.
   A useful question is “Does the total in the report equal the sum of the selected rows?”
   A person can still edit the goal.

2. **Give a worker a turn.** A runner leases the work, taking the task to `running`.
   The task ID survives restarts. The run ID identifies this attempt.

   Its generation identifies the task version, and the stop generation changes when earlier work must lose authority.
   These existing checks keep a late worker from overwriting a pause or cancellation.

3. **Save the draft.** The task keeps a draft outside the Git checkout in `report/alpha.txt` and links to it from `report/latest`.
   An absolute target of `/workspace/report/alpha.txt` used to fail capture even though the file was inside the guest.
   Capture now stores `alpha.txt` for that link.

   It checks both inherited and changed links for loops and escapes before allocating the upload.
   A replacement runner can restore the tree at a different host location. A background process still needs a restart.

   If the person pauses, the daemon cancels current work and fences off the old report.
   Resume queues a new generation from the last committed save. Unsaved work can be lost.

4. **Ask and stop.** When the worker reports an `ask_user` question, the daemon creates the card during settlement.
   The task can be `blocked` while the asking turn says `waiting`.

   Previously the database could record the answer and then refuse to queue the turn that delivered it.
   Now one transaction writes the answer, any access change, the continuation and its opened history entry.

   A refusal rolls back all of them so the person can try again.
   A retry of a committed answer reads the winning receipt.

   The scheduler [waits for events](datastore_scaling.md) and never polls the queue.
   After a silent notification loss, the saved turn can wait indefinitely for another wake, new runner capacity or reconnection.

   The [lost wake test](../../rustd/crates/e2e/af_e2e/tests/test_integration_runner_stream/authority/lost_wake.rs) shows two heartbeats issue nothing.
   The next wake issues the older turn first.
   [GitHub waits](../../rustd/crates/daemon/afd_fleet/src/durable_task/waits/mod.rs) have their own timer for missed webhooks.

5. **Continue after an answer.** The reply to the question can wake the blocked task.
   A restore that lacks the question in its saved context can still lead to another question, even if the card exists.

   An **access request** can already be open before the worker reports its stop.
   If the decision arrives early, settlement can advance the queued continuation once the other required decisions are in.
   Denying access delivers a denial without granting access.

   A replacement worker reads saved history and the answer. The original turn remains historical.

   Before, that turn could keep saying “Waiting for reply”.

   Now the page checks the parent turn, the continuation actor, workspace, fleet and task.
   It says “Answered” on a match and “Reply requested” when the page lacks proof.
   Only a pending approval card asks the person to act.

6. **Check the result.** A decision model scores each statement.
   With the previous 0.95 minimum, 0.86 and 0.89 both left the same statement unmet even if the file changed.
   Previously the next instruction was generic and a repeated miss discarded the decision ID.

   New runs use a minimum of 0.80 for every statement. A score of 0.86 now clears that test.
   If a statement still falls short, the worker gets its name and a request for fresh evidence.

   The daemon checks two consecutive groups on the same task version. Both must yield `Continue` with the same unmet names.

   It can then record `goal_no_progress` separately from a missing prerequisite. A failed provider send does not count as a second judgment.

   A person or an authorized fleet run can steer or resume the task. Editing the criteria alone leaves it stopped.
   On the new attempt the worker checks the totals and uses `propose_change` for the regular report file in the checkout.

   When the daemon confirms publication, the streak resets. Changed symlinks cannot be published.
   The next step assumes a fresh passing assessment.

7. **Prepare the report.** In three separate tests the old daemon accepted an earlier passing assessment, a replaced checkpoint and a PR with a failing check.
   Now it checks the reported decision against the run and task version first.

   For a PR, the daemon reads GitHub outside the settlement transaction.
   It checks the open PR head, the latest run of each check and the legacy commit statuses.
   It refuses inconsistent totals, duplicate contexts or a conflict with the overall status.

   A green set gets a final head check before the database transaction.
   GitHub can still change after that read.

8. **Decide and record.** Under lock the daemon rechecks the decision and the latest save.
   If the runner names save 7 while the task points at save 8, it preserves save 8 and refuses the claim.
   It also checks the run, both generations, processed inputs, published changes and PR commit.

   New unread instructions can send work back to `ready`.
   An empty combined PR result or any completed result other than success blocks the claim, even with another check still running.
   Otherwise pending checks move the task to `waiting`, where a check update can wake it for another assessment.

   When everything passes, the task becomes `done`.
   The daemon records the accepted assessment against the prior generation in the same transaction that advances the task.
   A replay cannot charge the same decision again or invent another outcome for that generation.

The stricter completion rule prevents specific false successes.
An incorrect result can also receive a high score.
The [hosted report case](../../.agents/skills/aft-readiness/durable-tasks.md#e1-finish-the-right-report-after-an-interruption) compares the saved output with the original inputs.

### What a lower statement cutoff changes

A paired local probe called `af_wire::decision::goal_next` with cutoffs of 9,500 and 8,000 basis points.
It varied the total score across 0.7999, 0.80, 0.86, 0.89, 0.9499, 0.95 and 0.99.
Each score faced all four actions with probability 0.40 and confidence 0.25.

| Score for selecting the right file | Requests to complete at 0.95 | Requests to complete at 0.80 |
|---|---|---|
| 0.99 | 8 of 28 | 24 of 28 |
| 0.79 | 0 of 28 | 0 of 28 |

When all statements pass, the runner requests completion regardless of the model's action.
The 16 extra completion requests include four `WAIT` and four `BLOCKED` choices.

With `CONTINUE`, the illustrative 0.86 and 0.89 pair reaches the repeated miss at 0.95.
At 0.80 the first score already requests completion. The daemon still checks the save, authority and dependencies.

These synthetic cases measure routing. They cannot estimate correctness or how many overnight stops a lower cutoff would prevent.
The overnight records lack individual scores.

Verify the effective cutoff and [compare both policies on the same work](../../.agents/skills/aft-readiness/durable-tasks.md#e2-measure-the-cutoff-without-changing-a-run) during readiness.

### Baseline state and ownership

A task owns a thread. Each turn records a request or continuation. A run leases that work.

PostgreSQL holds the durable facts. A disconnected subscriber can miss a wake notification from core NATS.

```text
                     PostgreSQL  <------ agentsfleetd owns transitions
task_start -> ready --issue--> running --accepted completion----------> done*
                ^                 |  |---pending PR checks-----------> waiting
                |                 |  '---question, stop, bad proof---> blocked
                |                 '-----continue, unread input-------> ready
                +-- waiting: checks settle, head changes or input
                +-- blocked: current answer, input or resume
                +-- paused: resume

any nonterminal --pause--> paused       any nonterminal --cancel--> cancelled*
ready --target gone--> blocked          waiting --PR closed-------> blocked
running --replacement lease--> running  * terminal

agentsfleet-runner -> Firecracker guest: do work in a task workspace
                   -> TypeSafe: assess evidence under a reserved call
                   -> checkpoint storage: transfer files and history
                   -> agentsfleetd: submit report under the run fence
```

The [seven states](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/protocol/af_wire/src/durable_task/state.rs#L9-L30) include no task-level `failed`.
A failed turn can leave its task blocked. The [migration list](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_db/src/migration.rs#L144-L181) separates these records.

| Boundary | What the current writer does |
|---|---|
| Task and lease | [`fleet_tasks.sql:1–52`][db-20261108125000-fleet-tasks-sql-1] owns the goal, counters, wait and recovery pointer. [`insert.rs:54–75`][task-accept-insert-rs-54] starts ready. [`issue_run.sql:9–28`][task-sql-issue-run-sql-9] stamps task and stop generations on a run with its own fence. Issuing a run need not advance the generation. |
| Settlement | [`settle.rs:73–95`][task-report-settle-rs-73] discards stale outcomes. [Unread input](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/report/settle.rs#L113-L146) and eligible head changes requeue work. [`transition.sql:6–49`][task-report-sql-transition-sql-6] increments both generations and the resource version, then retires superseded work. [Measured usage](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/usage.rs#L23-L41) still counts. |
| Dependencies and controls | [`evidence.rs:102–116`][task-report-evidence-rs-102] distinguishes pending, changed and repeatedly settled checks. [`recheck.rs:134–150`][task-waits-recheck-rs-134] and [webhooks](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/waits/wake.rs#L240-L298) can wake a wait. See [target loss](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/head.rs#L200-L240), [steering](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/accept/input.rs#L46-L65) and [resume](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/control_ops.rs#L90-L114). A [criteria edit](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/statements.rs#L60-L98) advances the generation but only wakes ready or waiting work. |
| Human decision | [`stood.rs:41–103`][approval-stood-rs-41] commits the winning answer before [continuation admission](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_approval/src/inbox/resolve/mod.rs#L132-L159). Retrying the same action can repair that gap. [`admit_one.sql:193–217`][turns-sql-admit-one-sql-193] checks the asking generation and open siblings. [`settle.rs:241–263`][task-report-settle-rs-241] handles an answer that arrived before settlement. |
| Save and restore | The [guest packs link text](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/protocol/af_guest_wire/src/tree/pack.rs#L86-L90). [`capture.rs:123–177`][supervisor-recovery-capture-rs-123] builds the catalog, plans, uploads and commits. [`guard.rs:64–90`][task-checkpoint-guard-rs-64] checks the writer pin, owner, fence, generations and deadlines. [Publication](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/checkpoint/sql/publish_incremental.sql#L1-L18) advances the pointer and releases the pin. [Restore](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_supervisor/src/recovery/restore.rs#L97-L123) checks format and cursors. A [moved head](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_supervisor/src/recovery/restore.rs#L38-L61) permits history alone. |

## Why it exists

### Recurring stops across releases

| Development build | What changed or failed | What the evidence supports |
|---|---|---|
| [0.665.0](https://github.com/agentsfleet/agentsfleet/pull/990) | The closing ledger records 30 unavailable goal checks, 20 unavailable evidence events, four looping fleets and two received turns stuck after a database restart. | Separate provider failures from lost progress. The correction to Track I matters. [PR 159](https://github.com/agentsfleet/linkwarden/pull/159/checks) passed the changelog gate while `types-and-tests` failed. |
| [0.675.0](https://github.com/agentsfleet/agentsfleet/pull/991) | The retest recorded zero stuck continuations, 333 HTTP 400 responses, ten empty final summaries and 1,981 unmet events. One run recorded at least 59 consecutive misses. | [The old streak](https://github.com/agentsfleet/agentsfleet/blob/19326428109b9132775f7fc7a69328c4ac0c542f/rustd/crates/runner/afr_agent/src/loop/durable_task.rs#L43-L67) compared both names and the action digest. Changing read-only commands could erase the streak. |
| [0.685.0](https://github.com/agentsfleet/agentsfleet/pull/992) | No separate ledger surfaced. This row uses the merge and the next ledger's file retest. [Digest comparison remained](https://github.com/agentsfleet/agentsfleet/blob/6b4d655ba823dca9031b2c43b394bd28e3190542/rustd/crates/runner/afr_agent/src/loop/durable_task.rs#L55-L67). | [File reads](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/checkpoint/files/open.rs#L91-L99) attest to readable bytes. [FS10](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/docs/architecture/config_reference.md?plain=1#L277) sets retention, including 14 days after task end. Neither establishes the entire objective. |
| [0.695.0](https://github.com/agentsfleet/agentsfleet/pull/993) through [0.705.0](https://github.com/agentsfleet/agentsfleet/pull/994) | Track E.1 reports four summaries for 5.15 MB of evidence and zero HTTP 400 responses. Track I was seeded only. | [The profile](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/deploy/local/bootstrap-decision.ts#L1-L26) estimates 262,000 tokens as 524,000 bytes. [Oversize or raw 400](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_agent/src/loop/durable_task_evidence.rs#L43-L101) triggers summarization and remembers the smallest refused size within the run. [Cut or empty output](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_agent/src/loop/durable_task_evidence.rs#L185-L235) gets one retry. [Stop text](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_agent/src/loop/stopped.rs#L83-L115) distinguishes key, rate and provider failures. |

### Four couplings behind the failures

1. **The worker defines the test.** A [decision profile](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_agent/src/offer/mod.rs#L14-L25) even controls whether task tools appear.
   The daemon [validates the recorded call](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/decision/authorize.rs#L29-L80), yet worker and daemon both use the same model answers.

   [All statements passing](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/protocol/af_wire/src/decision/answer.rs#L16-L25) wins even over `BLOCKED`.
   Otherwise [the rule](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/protocol/af_wire/src/decision/goal.rs#L52-L79) takes a valid `WAIT` or `BLOCKED` directly and continues on `DONE` or `CONTINUE`.
   This conflicts with the [documented action thresholds](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/docs/architecture/durable_tasks.md?plain=1#L145-L153) and [confidence rules](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/docs/architecture/durable_tasks.md?plain=1#L234-L244).

   The daemon [prefixes statement identifiers](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/decision/compile.rs#L43-L48) with `goal.`.
   The ledger saw `goal.task-completed` and `goal.task-finished`.
   Neither name tells a verifier which file to inspect.

2. **Repeated unmet names stand in for progress.** [DT12](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_agent/src/loop/durable_task.rs#L37-L67) counts matching [sorted unmet names](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_agent/src/decision/goal.rs#L95-L110) on [answer checks](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_agent/src/loop/durable_task.rs#L134-L168) that continue.
   Publication and slice checks skip counting. [Input](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_agent/src/loop/durable_task_inputs.rs#L121-L131), [confirmed publication](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_agent/src/loop/durable_task_effects.rs#L77-L80) and [a fresh harness](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_agent/src/loop/construction.rs#L38-L42) reset it.

   Rising scores and changed files can leave the same names unmet. Alternating unmet sets can consume many slices.
   The [wallet](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/docs/architecture/config_reference.md?plain=1#L230-L233) bounds total spend today.

3. **History doubles as attention.** [New asks](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/run/commit/question.rs#L34-L69) can have fresh identifiers.
   On [restore](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_agent/src/loop/entry.rs#L154-L166), a [missing question](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_agent/src/loop/recovery_notes.rs#L12-L29) can prompt a safe re-ask.
   To distinguish this from a new ask, compare the restored question, gate, answer input and successor for each generation.

   The [task panel](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/ui/packages/app/components/domain/tasks/TaskPanel.tsx#L57-L111) reads approvals separately.
   [Task activity](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/ui/packages/app/lib/task-activity.ts#L6-L15) describes progress. The [task heading](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/ui/packages/app/components/domain/tasks/TaskRunHeading.tsx#L15-L30) can look neutral while the historical turn stays amber.

4. **Different failures erase their cause.** [Final save failure](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_supervisor/src/run_loop/recovery.rs#L288-L311) and DT12 both clear the decision reference.
   [Settlement](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/report/evidence.rs#L61-L76) can label both `prerequisite_unavailable`.
   [Validation errors](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_supervisor/src/error/raise.rs#L16-L26) become [internal errors](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_supervisor/src/error/classify.rs#L226-L240), with [only the code and owner kind](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_supervisor/src/recovery/uploads.rs#L50-L55) and a [generic boundary message](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_agent/src/loop/stopped.rs#L35-L59).

   The [runner normally saves](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_supervisor/src/run_loop/recovery.rs#L166-L236).
   Only continuation and waiting pass the daemon's [fresh save check](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/report/evidence.rs#L69-L103).
   Only waiting [reads the live dependency here](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/report/prepare.rs#L61-L75).

   The [moved-head restart](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/report/settle.rs#L119-L127) explicitly exempts `Complete`.
   A passing decision alone cannot establish that checks still cover the current commit.

## How it behaves

### Proposed ownership

```text
 scoped input / answer / lease result / due timer / save / verifier receipt
                                |
                    agentsfleetd transaction
          lock owner -> validate identity and version -> reduce once
                                |
    PostgreSQL: task + inputs + outcome + at most one runnable continuation
                                |
         +----------------------+------------------------+
         |                      |                        |
       ready                 waiting                  stopped
   lease -> running      gate / checks / retry     paused / blocked
         |               event -> re-evaluate      done* / failed* / cancelled*
         +-- offer -> verify outside lock -> recheck facts in transaction

 * terminal for this objective. "failed" is proposed for true exhaustion.
```

1. **One writer per task.** Centralize the transition rule in `afd_fleet`.
   Keep a task per objective, a leased run per attempt, immutable settled turns, versioned gate decisions and immutable ready checkpoints.
   Record one current status, typed reason, next action and wake condition.

   Scope each command to tenant, workspace, fleet, task, objective revision and operation identifier.
   Check current authority before revealing a receipt. An identical replay returns the prior outcome and a changed payload conflicts.

   Serialize against the task and thread in a fixed lock order.
   Compare generation, stop generation, run fence, lease, input and effect positions as applicable.
   Use resource version for readers and a separate sequence for saves.

2. **One answer per decision.** The daemon assigns a decision slot to a verified need within the approved plan.
   Bind kind, subject, normalized arguments and permission revision.
   A new turn, rewording or restart cannot mint a new slot for the same need.

   In one transaction, record the winning answer, the input and the continuation or durable intent to wake.
   Release once after the asking run settles and its last required gate closes.
   Keep unrelated siblings independent.

   A denial stands for that request. Steering cannot grant access.
   For ambiguous matches, hold for review and show the prior decision without applying it to another action.

   Derive attention from current unresolved gates at the same resource version.
   Show “Answered” on the linked historical question, “Resuming” for an owed wake and “Status unknown” when linkage is missing.
   On reconnect, reread after gaps and reject older snapshots.

3. **Proof before completion.** An approved template or person must cover each original requirement.
   An empty, circular or incomplete checklist cannot authorize completion. The agent offers a result with evidence references.

   | Evidence | Role in the proposed decision |
   |---|---|
   | Agent declaration or `typesafe/jev-latest` score | Propose the next step or highlight uncertainty. Neither can pass or veto verified work. |
   | Deterministic file or tool check | A trusted reader verifies the promised path, bytes and semantics on the frozen save. Run trusted tests outside worker control. A digest alone proves identity. |
   | Required continuous integration (CI) checks | Read both paginated check runs and commit statuses. Match the trusted issuer, repository, current commit, policy and latest attempt for every required context. Refresh before commit and state when the observation held. |
   | Subjective or unobservable requirement | Require explicit human acceptance for this revision and evidence. Unknown coverage stays visible. |

   Require passing proof for the latest input, reconciled effects and current affirmative grants for every necessary permission.
   Resolve required questions and allow only authorized alternatives after denial.
   Bind proof and human acceptance to the exact save identifier and digest when files matter.

   Recheck that pointer inside settlement and invalidate affected proof on change.
   Recheck new inputs, head changes, edited requirements and effects before accepting.

   For example, an owner supplies the expected contents of `report/alpha.txt`.
   A reader compares the saved bytes and checks the requested link resolves to that file.
   With every other condition satisfied, 0.86 cannot block success and 0.99 cannot excuse a missing file.

4. **Recover the last proven save.** Keep the [single pending plan](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_db/schema/20261122090200_runner_checkpoints.sql#L63-L70), [plan replay](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/checkpoint/plan_replay.rs#L19-L47) and [commit replay](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/checkpoint/commit.rs#L33-L56).
   Freeze the contents and bind the manifest, history and cursor digests before the first commit request.
   Transfer bytes outside the transaction.

   At commit, recheck the pin, lease, head, owner and coverage.
   Compare the current pointer with the one observed during planning, even for a parentless full save.
   Expect null only if no earlier save existed.

   Require an increasing save sequence. Today's [parent check](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/checkpoint/commit.rs#L253-L263) applies when a parent exists.

   A lost reply requires a read of the recorded outcome before another plan.
   Keep the [matching receipt](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/checkpoint/commit.rs#L115-L137) readable independently of writer pin expiry through the reconciliation window.
   After expiry of that record, treat uncertainty as a hold.

   Check the merged base and changes before release and again on [restore](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_supervisor/src/recovery/source/task.rs#L39-L48).
   Reject absolute links, cycles and escapes. Offer repair while the lease still holds.

   > [!WARNING]
   > For `report/link.txt`, use the relative target `alpha.txt` and save again.
   > If a confirmed save exists, it remains available. Later changes may be lost.

   Show only an escaped workspace-relative path to an authorized viewer.
   Preserve [file access rules](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/checkpoint/files/open.rs#L91-L99) and disclose any unsaved interval.
   Restore verified files and history for a matching workspace.

   On a [moved head](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_supervisor/src/run_loop/durable_task_workspace.rs#L37-L75), start with a clean checkout and authenticated history alone.
   Discard file proofs for the old head.

### Stop reasons and progress

Store a reason, responsible party, safe next action, operation reference, last confirmed save and next wake with each transition.
These names describe proposed reasons. They reserve no public error codes.

| Reason | Decision and recovery |
|---|---|
| `transient` | Release compute. Retry within the remaining allowance after backoff and any provider delay. Keep the logical identity and [link each new send](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_supervisor/src/verbs/decision/mod.rs#L97-L100) to its predecessor. For current goal calls, [DT01–03](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/docs/architecture/config_reference.md?plain=1#L218-L220) allow five sends within 300 seconds. |
| `outcome_unknown` | Reconcile the original receipt before another external effect. Hold for review if the destination cannot prove the result. |
| `access_required` or `credit_required` | Block on a named account, permission, key or credit correction. Check the fix before resuming. Distinguish a revoked connection or wrong model key from a provider rate limit. |
| `decision_required` | Wait without compute or a default answer. Preserve the question through an approved work deadline. Pause dispatch until renewed. |
| `invalid_link` or `save_unconfirmed` | Offer bounded repair for a known file error. Reconcile unknown publication before discarding changes. A stale writer loses authority immediately. |
| `no_progress` or `exhausted` | Stop unchanged work for review. Mark the objective failed only on proven impossibility or exhaustion of its authorized work. Keep user pause and cancellation distinct. |

Count newly proved requirements and confirmed changes across attempts.
A different command, a repeated summary or a new runner grants no more work.
Retain the assessment reference even when stopping.

A lifetime guarantee needs **Indy's approval** for a wall deadline and finite work and spend allowances.
Reserve atomically under the shared grant lock for children, retries and [report-driven successors](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/accept/source/mod.rs#L88-L108).
Charge once per operation, including late results, and retain uncertain reservations until reconciled.

Without a grant, hold autonomous admission for review. A scheduled job needs its own approved authority.
Recover due waits, expired leases and missed notifications with a database sweep.

## Limits

### Mira's adversarial review

“Landed” means the first design needed a change. “Held” means an existing rule resisted the example.
These are design tests, without live fault injection.

| Attack | Result | Final rule or counterexample |
|---|---|---|
| Worker drops a requirement, writes a passing test or swaps a file after verification | Landed | Freeze an independent requirements list and check the verified save again at settlement. Escalate uncovered scope to a person. |
| High score with a hidden red check, stale commit, newer rerun or missing status | Landed | Require complete coverage and fresh observations. Today's [wait logic](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/github/status.rs#L34-L46) wakes on a failure or all completions and [reads legacy statuses](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/github/status.rs#L184-L187) only when check runs are empty. |
| Low score despite all proofs, or 5.15 MB of output hiding a failure | Held | A score cannot veto full proof. A summary cannot certify success. Keep structured exit status and evidence references outside clipped text. |
| Crash after an answer, duplicate delivery, paraphrase, denied access or unrelated sibling | Landed | Save one scoped decision and its wake together. Recover an existing answer by slot. A new permission needs a new grant. |
| Cancel, steer or edit during a run. An old timer returns after rearming the same commit. | Landed | Suppress stale writes, including [cached checks](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/waits/sql/update_checks.sql#L3-L9). Compare the [wait sequence](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/waits/sql/arm.sql#L5-L13). After an edit, revalidate open needs and stage one successor or a visible hold. Never carry permission across a scope change. |
| Flaky provider, silent child, unanswered question, free loop or restart via chat | Landed | Reap expired leases, require a positive work reservation even for free calls, and share the grant across descendants. No automatic renewal. |
| Absolute link, chained escape or cycle, followed by guest loss | Held for containment, landed for recovery | Keep [full graph checks](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_supervisor/src/recovery/links.rs#L6-L14). Let the worker correct the link before teardown. A daemon needs an authorized restart and health probe. |
| Deploy after commit but before reply, expired pin, old writer or conflicting replay | Landed | Read the immutable result with current authority. Fence every new write, reject changed contents and never roll back the pointer. |
| Ambiguous `/extracts` response or session rotation | Held for single-send reads | Allow one local read only on a 502 or 503 with [`UZ-WEB-009`](https://docs.agentsfleet.net/api-reference/error-codes#UZ-WEB-009) and [explicit permission](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_supervisor/src/error/raise.rs#L108-L111). Test delayed rotation and crash before save with synthetic sessions separately. |
| Replace everything while older runners and questions remain live | Landed | One writer per owner. Replay read-only, drain or isolate old work, and reconcile effects before cutover. |

### Checks against the baseline

A local probe called `af_wire::decision::goal_next` with `statement_min_bps=9500`.
It tried 0.86, 0.89, 0.9499, 0.95 and 0.99 against all four actions at probability 0.4 and confidence 0.25.
All 20 followed the rule above.

The isolated `UnmetStreak` implementation escalated only on the fourth check in A, B, A, A.
After reset, A continued. The manifest validator accepted `alpha.txt` and rejected `/workspace/report/alpha.txt`.

A two-process CLI probe used an empty state directory and aged the lock by adjusting its timestamps.
The turn formatter returned “Waiting for reply” for the old row and “Completed” for a processed continuation.
The formatter receives no approval state.

### What the models tested

The architect and Mira ran finite, local models. Mira independently repeated the transition checks.
Deliberately broken variants measure how often each fixture catches the fault.

| Model | Trials and result | Broken control |
|---|---|---|
| Completion | 131,072 combinations of file, check and status evidence, six yes/no preconditions and four scores. Only the four fully verified cases passed. | With all preconditions true, score-only decisions disagreed 1,024 times. Omitting the required commit status produced 28 errors. |
| Gates | 12,360 orderings of settlement, two answers, steering and a stale timer, with optional replay and pause or cancel. Zero lost or extra wakes. | Splitting the answer from its input broke 10,860 traces. Waiting on unrelated siblings broke 4,224. |
| Checkpoints | Zero violations across 60 single-pending orders and 1,440 stronger fault cases allowing competing full saves. The current index excludes the latter concurrency. | Ignoring retirement broke 16 of 60. Removing the previous-pointer and order guards broke 336 of 1,440. |
| Work | All 161,051 five-event schedules respected three synthetic work units with a final deadline sweep. Another 1,024 paths checked inherited authority. | Resetting at each run spent five units. Minting a grant per successor overspent in 456 paths. Omitting the sweep stranded a gate. |

The models assume serialized decisions, accurate verifier coverage and eventual sweeps.
They cannot establish database isolation, provider delivery or crash recovery.
External checks can change after the observation time.

### Concurrent transactions

I tested the proposed rules in disposable PostgreSQL 19 tables at `READ COMMITTED`.
The second transaction reached a lock before the first committed.
These checks cover specific transaction orders on a synthetic schema.

| Test | Result | Control |
|---|---|---|
| Parent and child request the last unit | Only one conditional update reserved the unit. | Checking before updating admitted both. |
| A verifier approves save 7 while save 8 commits | Checking the pointer during settlement rejected stale proof. | Omitting the check marked save 8 complete. |
| A grant races a denial that holds the row | The denial stood and produced one wake record. | Disconnecting before commit left neither row. Submitting a grant and replaying it produced one answer and one wake. |

These synthetic transactions did not run the application’s delivery or recovery code.

### Changes in this branch

The daemon owns the final decision. The worker supplies a result, the current save and its latest assessment.

A task can still block after useful work. The new checks keep specific failures identifiable.

| Boundary | Change | Remaining limit |
|---|---|---|
| Goal | [Task creation](../../rustd/crates/runner/afr_tools/src/verbs/tasks/criteria.rs) rejects identical evidence and common questions about the task's own status. A retry names missing evidence. [Settlement](../../rustd/crates/daemon/afd_fleet/src/durable_task/decision/authorize.rs) checks two distinct, paid assessments on one task version before recording `goal_no_progress`. | The score threshold stays in force. Wording checks cannot prove that a statement covers every requirement. |
| Save | [Capture](../../rustd/crates/runner/afr_supervisor/src/recovery/links.rs) makes safe absolute guest links relative. [Completion](../../rustd/crates/daemon/afd_fleet/src/durable_task/report/evidence.rs) verifies the current save against its owner, generation, input, published work and target. | API-only work with no save can finish. A verified checkpoint proves custody and coverage. It does not prove its files meet the objective. |
| Pull request | The [GitHub reader](../../rustd/crates/daemon/afd_fleet/src/durable_task/github/status.rs) checks both check runs and commit statuses. A green result gets a final head read. An empty combined result blocks completion. | A job that never reported is invisible without an independent list of required checks. GitHub can change after the last read. |
| Human decision | The [approval writer](../../rustd/crates/daemon/afd_approval/src/inbox/resolve/stood.rs) stages the answer and its continuation together. [History](../../ui/packages/app/lib/turns/turn-gate-state.ts) says “Answered” only for a matching continuation. A page without that proof says “Reply requested”. | The approval card owns pending action. A different question with similar text still needs its own answer. |
| CLI | Both the [local lock and its reclaim guard](../../cli/src/lib/state-lock.ts) respect a live owner even after the stale interval. On recovery, Bun’s SQLite library locks an empty private file while the process replaces dead markers. | The empty `.reclaim.sqlite` file remains on disk. A lost refresh response can still leave the exchange ambiguous. |
| Extracts and publication | The audit identifies where a request or save trace would distinguish the plausible causes. | No evidence justifies retrying a potentially consumed request or overriding a newer writer. |

The [additive migration](../../rustd/crates/daemon/afd_db/schema/20270102050000_fleet_task_assessments.sql) creates `fleet.task_assessments`.
For an outcome audit, join its `id` to `runner.decision_calls.id` to identify the reporting run and policy.
Compare the stored task, fleet, workspace, generation, stop generation, goal hash, input and publication positions with the task version at assessment time.

Read `status`, `reason`, `created_at` and `checkpoint_id` together.
A blocked task may retain an older recovery point. History never extends file retention.

The checkpoint column records the pointer under the settlement lock.
A later save in the same generation can arrive after the model scored the work.
The row cannot establish which bytes the model saw.

The daemon inserts the row in the same transaction as the transition. An unverified report cannot create one.
Deleting the task removes its rows.

Mira also challenged the order of events in this implementation.

| Counterexample | How the branch handles it |
|---|---|
| An older passing decision arrives after a newer unmet one | At commit the daemon checks for a later goal call in that run. |
| Provider retries or a rejected request precede a summary | Only a previous accounted result can support a repeated unmet set. The daemon checks the two action groups and task versions. |
| A changed count or duplicate check ID appears between pages | Completion follows both paginated APIs and refuses an inconsistent listing. |
| Two access cards open on one turn | The sampled queue excludes a held answer while its sibling remains open. Access grants survive individually. The final answer can supersede an early wake. |
| A slow process owns the secondary reclaim file | The file carries the writer’s identity so a timeout alone cannot evict a live owner. |
| Two processes observe the same abandoned lock | Only one process at a time can inspect and remove the old reclaim marker. |
| A delayed GitHub reply arrives on a later wait for the same commit | The daemon checks the task generation and wait sequence under lock before updating checks or waking work. |
| A workflow and an unrelated status both use the name `lint` | A webhook cannot replace another source or known identifier by name. |
| A webhook advances a check while an older poll is still in flight | The poll compares the stored checks under lock. A changed set keeps its progress and schedules a fresh observation. |
| One check run passes while a legacy context remains pending | Every refresh reads both sources. The saved observation retains pending legacy work. |
| The overall GitHub result changes while the page count stays the same | The daemon checks agreement across pages and against the collected statuses before accepting completion. |
| Two pending cards with one action would send a reply to different turns | The transaction refuses conflicting destinations. Duplicate cards on one turn can still share the same answer. |

Use one revision for the daemon, runner, CLI and dashboard. Rehearse on a separate development database with the matching schema.

Before switching revisions, account for live work, outstanding gates and committed effects.
A rollback also needs a matched set of binaries and a compatible database.

### Decision and rollout

| Choice | Scope and cost | Reversibility |
|---|---|---|
| **A · targeted changes** | Keep the tables, checkpoint format and turn history. Centralize settlement, add scoped proof and gate records, then change the reader. For a two-week pilot, limit automatic verification to files. | Run the new decision in observation mode first. Stop new admissions if the pilot fails and reconcile accepted operations. |
| **B · replace task orchestration** | Rebuild task scheduling, attempt ownership, gate delivery, proof storage and projections together. Replace the runner and API interfaces as a pair. Every active wait, saved chain and client needs a cutover plan. | Rehearse on an isolated copy. Drain the old service before transferring ownership. After new effects, reconcile and roll forward. |

Choose B only if A cannot enforce one writer and atomic wake-up under contention.
The approved targeted fixes cover the boundaries above.
Independent requirement ownership and a shared work allowance remain design decisions.

1. **Reconcile the baseline.** Join each admission to its tasks, generations, runs, gates, decisions, saves and final states using full identifiers.
   Record question identity, answer consumption and the last verified proof at each stop.
   Label complete, incomplete and unknown separately before and after steering, by workload and deployed revision.

   For extracts, join the [web call](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/run/web/mod.rs#L163-L196), vendor status and request error.
   For saves, compare plan, base, writer fence and commit outcome before attributing a failure to deployment.

2. **Replay without writes.** Compare current decisions with the proposed rule on the same cases.
   Include unanswered gates, changed heads, wrong keys, empty summaries, stale timers, missed notifications and late reports.
   Keep the current decision profile until [tool selection](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_agent/src/offer/mod.rs#L14-L25) and [report authorization](https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/decision/authorize.rs#L62-L80) support typed evidence together.

3. **Pilot new file tasks.** Use a separate development environment and a matched daemon, runner and clients.
   Drain earlier owners or isolate them without inferring answers or proof during import.

   Race parent and child for the last authorized unit and verify only one proceeds.
   Rehearse restart before and after each database commit, including a lost reply and a delayed old runner.

4. **Expand only on evidence.** Repeat the mixed soak and the hidden-check workflow.
   Require zero false completions, repeated decisions, duplicate effects or charges, stale writes, missing wakes, restore mismatches and cross-scope leaks.
   Stop on the first violation or any unowned runnable work.

   Require fewer verified false blocks on matched tasks without increasing review holds, unknown outcomes, time or spend per verified result.
   Keep PR completion under review until both check sources and their required inventory pass.
   Freeze admissions on failure and reconcile saved receipts and effects before resuming.

## Related pages

- [Current task behavior](./durable_tasks.md)
- [Checkpoint capture and restore](./checkpoints.md)
- [Readiness evidence and recovery checks](../../.agents/skills/aft-readiness/reliability.md)

[tools-verbs-tasks-mod-rs-119]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_tools/src/verbs/tasks/mod.rs#L119-L149

[wire-durable-task-statement-rs-16]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/protocol/af_wire/src/durable_task/statement.rs#L16-L37

[agent-loop-durable-task-rs-300]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_agent/src/loop/durable_task.rs#L300-L318

[supervisor-recovery-layout-rs-82]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_supervisor/src/recovery/layout.rs#L82-L89

[wire-durable-task-checkpoint-manifest-rs-304]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/protocol/af_wire/src/durable_task/checkpoint/manifest.rs#L304-L310

[supervisor-recovery-files-rs-172]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_supervisor/src/recovery/files.rs#L172-L185

[turns-view-history-statement-select-fleet-page-sql-1]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_turns/src/view/history/statement/select_fleet_page.sql#L1-L27

[ui-components-domain-turns-TurnsList-tsx-61]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/ui/packages/app/components/domain/turns/TurnsList.tsx#L61-L67

[ui-lib-turns-turn-summary-ts-258]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/ui/packages/app/lib/turns/turn-summary.ts#L258

[api-web-rs-58]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_api_runner/src/handler/runner/web.rs#L58-L104

[core-problem-web-rs-41]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/foundation/af_core/src/problem/web.rs#L41-L74

[task-refusal-rs-54]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/refusal.rs#L54-L59

[supervisor-downlink-mod-rs-165]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_supervisor/src/downlink/mod.rs#L165-L187

[cli-commands-auth-token-refresh-ts-34]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/cli/src/commands/auth/token-refresh.ts#L34-L36

[cli-lib-state-lock-ts-98]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/cli/src/lib/state-lock.ts#L98-L105

[agent-loop-finish-rs-193]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_agent/src/loop/finish.rs#L193-L208

[agent-loop-recovery-notes-rs-48]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_agent/src/loop/recovery_notes.rs#L48-L65

[db-20261108122600-fleet-approvals-sql-39]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_db/schema/20261108122600_fleet_approvals.sql#L39-L52

[db-20261108125000-fleet-tasks-sql-1]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_db/schema/20261108125000_fleet_tasks.sql#L1-L52

[task-accept-insert-rs-54]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/accept/insert.rs#L54-L75

[task-sql-issue-run-sql-9]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/sql/issue_run.sql#L9-L28

[task-report-settle-rs-73]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/report/settle.rs#L73-L95

[task-report-sql-transition-sql-6]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/report/sql/transition.sql#L6-L49

[task-report-evidence-rs-102]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/report/evidence.rs#L102-L116

[task-waits-recheck-rs-134]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/waits/recheck.rs#L134-L150

[approval-stood-rs-41]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_approval/src/inbox/resolve/stood.rs#L41-L103

[turns-sql-admit-one-sql-193]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_turns/src/sql/admit_one.sql#L193-L217

[task-report-settle-rs-241]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/report/settle.rs#L241-L263

[supervisor-recovery-capture-rs-123]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/runner/afr_supervisor/src/recovery/capture.rs#L123-L177

[task-checkpoint-guard-rs-64]: https://github.com/agentsfleet/agentsfleet/blob/c681b43a1abb68d68148d5445845562ec7403ae7/rustd/crates/daemon/afd_fleet/src/durable_task/checkpoint/guard.rs#L64-L90
