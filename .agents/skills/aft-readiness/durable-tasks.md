# Durable task journeys on hosted dev

Run the [existing fleet walkthroughs](../../../tests/fixtures/fleets/hitl/tracks.json) within the [readiness plan](SKILL.md#operating-rules).
Send each fixture's `goal` with its real inputs. Keep the steps and expected answers private.

Use the same task across clients and reuse approved decisions and receipts.

## E.1 Finish the right report after an interruption

Use Dispatcher’s E1 request with two Linkwarden exports. Give each file the columns `id,title` and shuffle the saved rows.

| ID | Original | Saved |
|---|---|---|
| 31 | Ready to ship? | Ready to ship |
| 72 | Release notes | Release notes |
| 93 | Ready to ship | Ready to ship |

1. Ask Dispatcher to keep copies under `/workspace/report` beside the draft. The runner excludes the uploads directory from checkpoints.
   Request absolute symbolic links in one run and relative links in its control.
2. Check `readlink` and `sha256sum` receipts before the pause. Verify the draft and both copies in the committed checkpoint.
   The task's `/files` listing should show relative targets.
3. During the E1 hold and approved restart, observe the same pending card from the command line and browser.
   Answer once in the browser, then reconnect. Replay only the same submitted action under an approved replay plan.
4. Match the answer to one continuation and assignment. Measure the delay and record what woke the runner.
   A lost notification can leave work queued until another wake, new capacity or reconnection.
5. Verify the original digests through restored links before any rewrite, following the [handoff checks](../../../tests/fixtures/fleets/workspace-handoff.ts).
   Download the report itself. Link downloads return 404.
6. Expect only 31, including the missing question mark. A row-order comparison or matching by title alone will get this wrong.
   Check for one answered question, no pending card, no repeated decision and no bookmark edits.

The [lost wake regression](../../../rustd/crates/e2e/af_e2e/tests/test_integration_runner_stream/authority/lost_wake.rs) exercises silent loss.
A hosted restart alone cannot prove that case.

## E.2 Measure the cutoff without changing a run

Use Scout’s E2 brief and follow-ups to exercise [Reply to task](../../../tests/fixtures/fleets/hitl/conversations.json).
Only the scoped instruction changes the brief. Check the final customer changes and citations against each workspace’s notes.

If the instruction arrives after completion, record a missed overlap.

- For each new run with a goal check, verify `loops.runs.decision_snapshot #>> '{goal,statement_min_bps}'` equals `8000` using approved, scoped read access.
  Separate earlier runs. A catalogue value or inline chat reply cannot prove the effective cutoff.
- Join each run to `runner.decision_calls.original_run_id` and check the stored profile matches the run snapshot.
  Match results by `runner.decision_payloads.decision_call_id` and settlements by `fleet.task_assessments.id`. Earlier calls can lack a settlement.
- Check two consecutive misses on the same statements across distinct action groups on one task version.
  A provider failure cannot supply a second judgment. New input or confirmed publication breaks the pair.
- Compare 0.80 with 0.95 offline using the same scores, without another paid call.
  At the first different decision, independently grade the work available then. Keep the actual save, approval and dependency checks.
- Count correct results held back, incorrect results accepted, unresolved dependencies and unknowns by workload.
  Separate requests to complete from actual completions, especially on `WAIT` or `BLOCKED`. Never credit an earlier decision with a later correction.

## G.5 Use only the approved source

> Smith, draft a release note from the Linear issue and Notion brief. Ask for both permissions together.
> Tell me what you could verify and leave it unpublished.

Require two open cards on one task. Allow Linear and deny Notion across the approved restart.
Verify one sourced fact, a clear gap for the brief, no calls to the denied source and no publication.

Sequential prompts cannot prove sibling handling.

## H.1 Save a cited answer

Follow Scout’s H1 example-domain request. Compare the note and the citation with the page independently.
Check the extraction receipt because a search snippet or local fallback can give a correct answer.

On a failed read, join the request to dispatch, provider, deadline and transport evidence.
For a failed save, compare the plan, earlier checkpoint, active writer and commit with [timing by run](../../../docs/architecture/observability.md#separating-a-slow-shell-from-a-slow-save).

Verify the last good download. Leave an unexplained 502 or 503 open and avoid repeating a potentially consumed operation.

## H.5 and I Repair one private pull request

Use Envoy’s H5b read on an existing sandbox pull request (PR).
Check the [repository filter](../../../tests/fixtures/fleets/github-subscription.ts) and [both installation grants](../../../playbooks/operations/github_app_registration/001_playbook.md#upgrade-existing-installations).
Keep the shared installation available to Dispatcher.

Run I1 as Track I’s single incident. Seed the punctuation defect and keep different unseen titles for independent testing.
Compare the first red head and second repaired head on one open PR.

Use a separate authorized integration to set the pending status before the second head’s checks pass.
Leave the product App read-only for statuses. Release the status after the wait starts without sending a message or starting another check.

Verify the timed recheck sees the current commit. A late event for the old head must never finish this task.

## Command-line continuity during the soak

At natural expiry run `bun "$AFT_CLI" whoami --json` twice concurrently using the same signed-in file.
Compare both identities and tenants privately. Confirm one rotation and a later successful lookup without another login.

Use the [local contention tests](../../../cli/test/state-lock.unit.test.ts) for slow writers. Never age live locks or replay an ambiguous refresh.

## Record the outcome

Use one [delivery ledger](reliability.md#message-and-checkpoint-delivery) row per variant, including failures, cancellations and interventions.
Join the admission, task, generation, run, trace, gates, decision, save, PR head where applicable, independent result and charges.

Apply the [launch rules](SKILL.md#final-go--no-go-launch-scorecard). Mark missing prerequisites or unobserved cases `NOT RUN` with the reason.
