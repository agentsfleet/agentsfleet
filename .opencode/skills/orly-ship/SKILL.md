---
name: orly-ship
description: |
  Review, close and ship a built stream: gstack review plus the
  orly-standards-reviewer agent, CHORE(close), `orly gate pr`, the Pull Request
  body, babysitting CI and greptile, and landing after the owner merges. Use on
  "ship it", "open the PR", "close M{N}", "babysit", after any push, or "it merged".
---

# orly-ship

This skill owns the steps from review to land. Pull Request rules live in
`.orly/standards/pr.md`, changelog rules in `.orly/standards/changelog.md`.

## Steps

1. **Check the setup.** Run `orly doctor` and stop on any red line.
   If starting fresh with `workflow.memory`, load Notion `Core Rules`, `Projects`, and latest `Sessions` (`MEM-BOOT`).
   Fetch the target base branch, record its revision, ensure this branch contains it, and reconcile release versions before publishing.
2. **Review.** Run `orly rules --json` once on the branch diff, then run gstack
   `/review` and `orly-standards-reviewer` on the diff against the spec, routed
   rules, and repository instructions. Pipe the reviewer's JSON output into
   `orly review` to record a signed receipt for `HEAD`.
   Fix findings or record verbatim deferrals with `orly note`, and recheck affected changes after repairs.

   Record each review separately per `PR-REVIEW`. A partial gstack review is not done; another review does not fill that gap.
3. **Baselines.** Copy base-commit Continuous Integration (CI) counts and run URL into Session Notes.
   Measure missing lanes at the merge base in an isolated checkout (`TEST-DELTA`).
4. **Close and commit (CHORE(close)).** Verify every Dimension against existing acceptance criteria.
   Commit code, changelog and affected docs, sweep stale references (`CHR`), and check `git status --porcelain=v1 -uall` is empty.

   With `workflow.memory` active, close the outcome into Notion (`MEM-HANDOFF`, `MEM-BOUNDARY`) and delete this finished `active/` spec.
   Otherwise move it to `done/` with `Status: DONE`.
   Pending CI does not reopen completed work, and failed verification stays visible (`PR-SPEC`).
5. **Push and gate.** Push the branch, then run `orly gate pr --require-review` once on the final pushed tree.
   Use `--reuse-verification` only for reviewed hermetic policies (`TEST-LANE`).
   Every required criterion passes or carries an owner override.
6. **Publish for review.** Open a ready-for-review PR (or promote an existing draft from this stream) unless the owner explicitly requests a draft (`PR-BABYSIT`).
   Review readiness does not waive checks or authorize merging.
7. **Propose lessons.** Summarize observed lessons in a few lines after publishing the PR.
   With `workflow.memory` active, log reusable preferences in Notion per `MEM-CAPTURE`.

   For Orly harness updates, cite the evidence, exact source file and proposed change.
   Ask the owner to approve updates not already authorized; honor existing approval.
   Ask once per unchanged proposal and record the decision in Session Notes.

   No reply is not approval, and with no actionable lesson say so without inventing a rule.
   Do not edit generated copies or update consumer pins.
   Continue checks and review follow-up while the proposal awaits an answer.
8. **Babysit.** Poll CI checks and greptile threads, fix what this diff broke, and answer every thread (`PR-BABYSIT`).
   Stop after two consecutive quiet polls with CI green; never use `gh pr checks --watch`.
9. **Verify the handoff.** Read final state from Git and the forge before reporting done:

   - with `workflow.memory`, the Notion `Sessions` row is written and this spec is removed from `active/`; otherwise `done/` holds the `DONE` spec with every Dimension done;
   - the tree is clean, local HEAD, upstream and PR head agree, and the branch contains the fetched base;
   - the PR is ready for review (or carries the owner's explicit draft request), companion PRs are cross-linked and verified, and review threads are triaged;
   - gate, CI and review outcomes name this revision, with pending or failing checks reported explicitly.

   For GitHub, run the live-state assertion unless a draft was requested:

   ```bash
   gh pr view "$pr_url" --json isDraft,headRefOid,statusCheckRollup,url \
     --jq 'if .isDraft then error("PR is still draft") else . end'
   ```

   Expected output:

   ```text
   {"headRefOid":"<varies>","isDraft":false,"statusCheckRollup":"<varies>","url":"<varies>"}
   ```

   Use equivalent live metadata on other forges.
   Pending checks keep follow-up running; a blocker report names the exact failing check, evidence and required action.
10. **Land.** After the owner merges, pull the default branch, delete the merged branch with `git branch -d`, and remove its worktree without `--force`.

## Codex cloud tasks

Follow the user's explicit publishing authorization in cloud runtimes.
Opening the Pull Request includes the feature-branch push and required final gate; it does not authorize merge, release or a consumer pin update.

Paid burst runs still require explicit authorization (`orly-burst`).
When publishing is not authorized, stop with concrete prepared changes and verification evidence for the owner.
