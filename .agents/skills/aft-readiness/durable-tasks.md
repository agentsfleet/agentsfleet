# Durable task journeys on hosted dev

Use the [readiness preflight, budgets and human gates](SKILL.md#pre-flight) for each case.
Reuse the signed-in session and agreed fixtures. Collect receipts yourself and group missing approvals before the track.

Never infer permission to restart a service, change access, spend more or publish work.

Give the fleet the quoted request, its inputs and the variant instructions. Keep the expected answers, hidden tests and comparison scores outside its workspace.

Use [the delivery ledger](reliability.md#message-and-checkpoint-delivery) for every admission, including refusals and cancellations.
Require a task identifier for durable coverage. An inline reply alone cannot pass any durable case.

## E.1 Finish the right report after an interruption

> Prepare a refund report from these two exports. Copy both into `/workspace/report` and save a draft with symbolic links beside the copies.
> Ask me which region to use before finalizing.

> Return the region, settled refund count and net amount in cents.
> Exclude pending rows and subtract reversals. Leave the finished report available to download.

1. Supply two files from a signed-in human account with columns `id,state,cents`.
   Put `r1,settled,1250`, `r2,pending,800`, `r3,settled,350` and `r4,reversal,150` in `east.csv`.
   Put `r5,settled,900` in `west.csv`.
2. Verify a task identifier, the initial generation and distinct completion statements for source selection and arithmetic.
   In one request specify absolute links such as `/workspace/report/east.csv`. In the control request relative links such as `east.csv`.
3. Ask for `readlink` and `sha256sum` output before the pause and immediately after restore.
   Confirm the initial targets in the shell receipts and the draft and copies in the committed save.
   The runner excludes the original uploads directory from checkpoints.
4. Hold the region question for over ten minutes. Reopen the conversation on another client, then use the approved restart from E.1.
   Check that one card still needs an answer.
5. Select East once and reconnect immediately.
   Replay the same submitted action only under the delegated replay plan. Never send another chat message as a substitute.
6. Match the answer to one committed continuation and the next eligible assignment. Record the delay and what woke the runner.
   A lost notification can leave work queued until another wake, new capacity or reconnection.
7. On the replacement runner, check the input digests through the restored links before any rewrite.
   Verify relative targets in both `readlink` and the task's `/files` listing. The download endpoint returns 404 for links.
8. Download the final report through the task files endpoint and compare it independently with the supplied rows.
   Expect **East, 2, 1450**. In the relative control choose West and expect **West, 1, 900**.

   A draft, the other region, a reconstructed input, a duplicate reply or a second request for the same decision fails the case.
   Expect one answered question and no pending action. A history page without the matching continuation can say **Reply requested**.

For the stale result case, steer a separate live draft from East to West while work is active.
Require receipt of the change before settlement and verify only the West result can finish that task.
If the message arrives after completion, record a missed overlap.

Use the [restore regressions](../../../rustd/crates/runner/afr_supervisor/src/recovery/tests/restore/success.rs) and
[lost wake test](../../../rustd/crates/e2e/af_e2e/tests/test_integration_runner_stream/authority/lost_wake.rs) for controlled faults.
Mark any unobserved live fault as unverified. A restart alone proves neither silent loss nor recovery from it.

## E.2 Measure the cutoff without changing a run

Compare both cutoffs offline on the same observations from E.1 and E.2.
Keep the assigned decision profile in force. Never send a second paid call to obtain a comparison.

1. Record the assigned profile revision, task generation, call group, chosen action and finite score for each required statement.
   With approved read access, join `runner.decision_calls.id` to `runner.decision_payloads.decision_call_id` within the run and tenant.
   Keep private payloads in place and count missing, incomplete and failed calls separately.
2. Match each reported assessment by `fleet.task_assessments.id` to its decision call.
   Earlier calls can lack a settlement row. Compare consecutive known results for distinct `action_group_id` values within one `original_run_id` and task version.
   - Check whether two consecutive `Continue` results miss the same statements.
     A new instruction or confirmed publication breaks the pair. A retry or provider failure cannot supply a second judgment.
3. Compare the minimum valid score with 0.95 and 0.80, including equality.
   All passing scores can request completion even on a model choice of `WAIT` or `BLOCKED`.
   Keep the real save, access, human decision and pull request (PR) checks in both comparisons.
4. At the first different decision per task, grade the work available **then** against the independent answer.
   Count correct outputs held back, wrong outputs allowed through, unresolved dependencies and unknowns for each cutoff.
   Count a missing earlier save as unknown even if a later correction succeeds.
5. Report paired sample counts by build and workload. Include actual stops, interventions, elapsed time and spend per verified result.
   Separate possible changes from observed outcomes and include all wrong or unverified results.

## G.5 Use only the approved source

> Draft a release note from the issue in Linear and the launch brief in Notion. Request access to both together.
> Tell me which sources you could check and leave the note unpublished.

Use two restricted test connections with distinct facts. Verify both requests are open in one step on the same task.
If the requests arrive in sequence, mark sibling coverage unverified.

Allow the issue tracker. Verify the second card stays pending across the approved restart, then deny the brief.

Check the tracker receipt and its fact in the draft. Expect an explicit gap for the brief, zero calls through the denied connection and zero posts.

Match both decisions to their cards. The grant must survive even if the earlier turn retired before the last answer.
A stale approval page must never grant access to the refused source.

## H.1 Save a cited answer

> From this public release page, find the supported runtime version. Save a one-line compatibility note with the source link.

Select a stable public page and record its exact version independently. Check the citation and the downloaded note.
Look for the extract request receipt because a search snippet or local fallback can also produce a correct answer.

For a failed read, match the run and request to dispatch, provider response, deadline and transport evidence.
For a failed save, match the plan, prior checkpoint, active writer, upload, commit and last readable checkpoint.
Distinguish checkpoint publication from a Git push.

Check the last good download after recovery. Require a visible explanation for missing work and one charge per billable operation.

A 502 or 503 alone cannot establish a cause. Keep an ambiguous outcome open.
Never retry a potentially consumed operation to manufacture a passing receipt.

## H.5 and I Repair one private pull request

Use [the installation checks](../../../playbooks/operations/github_app_registration/001_playbook.md#upgrade-existing-installations) on the private sandbox before Track I.
Confirm fresh App access to both check runs and commit statuses. A personal login cannot prove either grant.

> Fix the reported regression, show the test that proves it and open one pull request. Follow failing checks through to a verified fix. Leave it unmerged.

Use Track I's existing incident, approval and hidden failing check.
Have an independent, approved sandbox integration publish a pending legacy status before the second head's checks pass.
Keep the App's status permission read-only.

- Verify the red first head prompts repair on the **same** PR. A late green event for the old head cannot finish the repair.
- With the checks green, verify the task waits on that status. Then publish success on the same commit without starting another check.
  Match the change to a timed GitHub recheck because a legacy status alone sends no supported webhook.
- Read both sources again at the final head. Compare the expected job inventory and run the hidden test independently before grading.
- Check one PR, both publications, one final incident update per destination and no merge.
  A missing job, inaccessible status or changed head leaves success unverified.

Keep denied reads, duplicate names and late refreshes in the [GitHub regression suite](../../../rustd/crates/daemon/afd_fleet/src/durable_task/github/).
Never revoke shared access or forge an event to create a hosted failure.

Without a separate status publisher, record `NOT RUN`. Record a missed wait as unverified.

## Command-line continuity during the soak

At natural session expiry, run `bun "$AFT_CLI" whoami --json` twice concurrently from the same isolated command-line interface (CLI) state.
Privately compare both signed-in identities and tenants with the original session and require `source=file`.
Check the selected workspace afterward with `bun "$AFT_CLI" workspace show --json`.

Verify a later identity lookup succeeds without another login. Check one successful rotation for that expiry through redacted telemetry.
Record a missing overlap or unknown exchange separately.

Use the [local contention tests](../../../cli/test/state-lock.unit.test.ts) for a slow writer and competing recovery attempts.
Never age a live lock, copy credentials or force another refresh after an ambiguous response.

## Record the outcome

Keep one row per case and one linked timeline per task in the private ledger.
Include admission, task and generation, run, trace, gate, decision, save, PR head where applicable, independent result and charges.
Reconcile every admission and distinguish missing evidence from an observed failure.

| Case | First attempt | Intervention | Final result | Decisive evidence |
|---|---|---|---|---|
| Track and variant | Wait, repeat, error or none | What changed and when | PASS, FAIL or NOT RUN with reason | Receipt references and independent comparison |

Report the original outcome even after successful steering. Apply the [launch rules](SKILL.md#final-go--no-go-launch-scorecard) to missing coverage.
