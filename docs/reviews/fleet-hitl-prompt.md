# agentsfleet live verification with Indy

Verify the primed agentsfleet development environment with Indy. Use an identified test workspace and disposable repository for each approved exercise.

- Begin in dev. Get Indy's explicit approval for each production action.
- Keep credential values out of chat, logs, and screenshots. Use configured secret references at runtime or have Indy authorize the session in the browser.
- At each track, state what you will run, what Indy must approve or observe, and the evidence that determines the result.
- Record bugs, latency spikes, confusing copy, and missing safeguards in one verification ledger. Give each issue a severity, reproduction, evidence link, and owner.
- Record a live pass after you observe the intended effect. Use the delivery destination, analytics feed, GitHub pull request, or actual scheduled fire as evidence.

## After a dev database rebuild

Record the dashboard revision and API revision. Check API readiness, the test identity, the default model, and the runner heartbeat. A reply to an authorized first message proves inference in the new workspace.

Reuse configured secret references. Start a new sign-in when the test identity needs one.

[Priming handoff](../../playbooks/PRIME.md#finish-and-hand-off)

When Indy is offline, continue the approved unattended checks. Leave OAuth, approval decisions, and independent delivery confirmation pending until the designated person observes them.

Start a timed soak or schedule within its agreed duration, load, and destinations. Record the actual observation window.

## Start with the live readiness drill

- Record the checkout commit, dev build, workspace, and run window. Open **Live readiness drill** and follow the incident from the first alert to Indy's decision, the pull request, and the scheduled follow-up.

  [Incident response](../human_app.html#hitl-i1)
- The same transcript includes the setup briefs. Each brief identifies the goal, the human checkpoint, and the evidence to collect.

  [Track inventory](../../tests/fixtures/fleets/hitl/tracks.json)
- Use the prime definition for each setup. It supplies the first message, follow-ups, integrations, and expected proofs. Record every fleet ID, including cooperating fleets.

  [Prime fleet definitions](../../tests/fixtures/fleets/)
- Keep related steps for the same incident, checkpoint, or schedule on the same dev fleet. Review requested access and external messages with Indy before sending them.
- Choose the matching conversation or tool case for presentation checks. Compare the observed behavior and receipt using the real inputs and identifiers for the run.

  [Conversation cases](../../tests/fixtures/fleets/hitl/conversations.json) · [Tool cases](../../tests/fixtures/fleet-tool-cases.json)
- For **Cause report review**, use a test checkout containing `CAUSE.md`. Send the inline prompt and compare the returned path and first two lines with the file.

  [Cause report reference](../human_app.html#tool-file_read)
- For **Failed title regression**, compare the command, failure label, and output with the failed dev turn. Use the actual pull request, paths, and session ID.

  [Failure reference](../human_app.html#restore-failure)
- Give each case one ledger row with its ID, fixture revision, reference link, and dev fleet ID. Add the run and turn IDs, expected and observed result, evidence link, and Indy’s sign-off.
- Record timestamps in IST and UTC. Link cooperating fleet IDs and later turns. Label local browser evidence and deployed evidence in the ledger.
- Mark an unobserved check **Pending**. For an unavailable tool, record the actual tool offer and the owner of any missing setup. A delivery receipt needs confirmation at the destination.
- Review both themes on desktop and phone. Check the selected fleet, Guffy at work and at rest, arriving text, history scroll, reduced motion, keyboard focus, and the recovery action. Review the transcript and Summary together.

## Exercise the tool inventory during release verification

Open **Run a release tool audit** with a disposable checkout in the actual dev workspace. Follow the five inline stages and compare each tool's input, receipt, and result with the observed run.

[Release tool audit](../human_app.html#tool-audit)

1. Restore the checkout and inspect files, commands, task state, questions, access requests, validation, and publication. Capture the checkpoint, affected files, and command result. Record the failed and interrupted outcomes when the approved setup produces them.
2. Open public sources, follow the browser link, inspect the captured page, and discover connector tools. Record the tool names, source URLs, returned resource, and approved service. Pause for each required connector or access decision.
3. Trace delegation, management calls, results, and delivery. Match parent and child records by ID. Verify the message or notification at its destination with Indy.
4. Observe a one-time schedule, a recurring check, and an event subscription. Record their IDs and fire times. Read back the state after pausing or removing each test resource.
5. Ask the fleet to save, recall, review, and forget a workspace preference. Check visible replies and the resulting preference state. Keep private tool names, arguments, and receipts out of the transcript.

Give every case a ledger row. Check historical tool names against saved turns and current tools against live effects. Use the approved test accounts for configured connectors.

[Tool receipts](../../tests/fixtures/fleet-tool-cases.json)

## Track E. Durable goals and sustained load

1. Start a real multi-step engineering goal. Pause it at `ask_user` or an approval gate and resume from a Firecracker checkpoint.
   - During the approved restart window, restart the runner or daemon while the goal is active. Check the checkpoint, restore, and workspace files across turns.
   - Confirm that retry delivers each `message`, `notify`, and `schedule` effect once. Compare token and runtime billing in the database and dashboard. Capture the completion summary.
2. Run the agreed load for four to eight hours or overnight with Track F. Mix chat, commands, web fetches, edits, and cancellations across test workspaces.
   - Observe daemon and runner memory, microVM cleanup, cgroups, processes, and checkpoint disk use.
   - Record Postgres pool saturation, lock waits, and slow queries. Inspect NATS connections, reconnects, and slow consumers.
   - Graph `5xx`, `UZ-RUN-*`, stale fences, and heartbeat drops alongside p50, p95, and p99 latency for turns and first text.

## Track F. PostHog and the overnight scheduler

1. With Indy watching PostHog, sign in, switch workspaces, create a fleet, and send a turn. Test secret replacement, settings, approvals, and the approved Pushover, GitHub, Slack, and MCP connections.
   - Match events to the declared names and fixed properties. Examine event properties and session replays for secret values, message bodies, tokens, and unexpected personal data.
   - Verify the `ph-no-capture` and `ph-no-record` behavior on secret dialogs.
2. Use three approved cron cadences, such as a 30-minute check, a 02:00 IST run, and an 08:30 IST digest. Include a one-time timer and a cancelled schedule.
   - Observe the schedules for a full 24-hour cycle. Send the morning summary to the approved Slack and Pushover destinations.
   - Compare scheduled and observed times for `Asia/Kolkata` and UTC. Count missed, duplicate, and cancelled fires. Confirm saved turns and runner recovery after any interruption.

## Track G. Subagents and background work

1. Run a parent fleet with three parallel subagents for research, verification, and a custom role. Check each child’s streamed output and completion. Confirm that the parent waits efficiently and reports combined token use.
2. Configure a hosted MCP server and a test host-bound secret, then spawn a non-MCP research subagent. Inspect the offered tools, run policy, and redacted records. Confirm that the child receives neither the MCP tools nor the hosted OAuth credentials.
3. Start a background process, observe its logs, and send input. Test stopping a child process and cancelling the parent while work is active. Verify cleanup of microVMs, child processes, and open runs.

## Track H. Live search, MCP, and integrations

1. Verify live `web_search` through the configured provider. Check rate and error behavior. Inspect the authorized diagnostics and receipts for accidental disclosure of the `search-exa` platform key.
2. Test Notion and Sentry MCP where configured, plus an approved custom MCP server. Obtain the required OAuth consent or the host-bound secret. Discover tools and invoke the approved read or write calls.
   - Exercise a failed probe and retry. Replace the test secret from the UI or with `--replace`. Revoke one fleet’s grant and verify that the second fleet still works.
3. Use a Slack `@mention` to wake the test fleet. Verify the thread reply, outbound `message`, and approval or escalation. Match thread IDs and check that replies contain no secrets.
4. Read, search, and write approved test pages through Notion MCP. Verify that OAuth refresh works after expiry and keeps the `refresh_token` out of runner data.
5. Connect Zoho and GitHub with Indy. Run the approved read and write calls, check the GitHub repository grant, and verify access after disconnect.
6. Check the tool offer before connecting Pushover. Connect it with Indy and verify that the callback removes `pushover_user_key` from URLs and logs. Check validation through `users/validate.json`.
   - Call `notify` and confirm receipt on Indy’s phone. Check that redaction protects secrets and retry produces one notification under `OncePerTurn`. Disconnect and check the tool offer again.
7. Exercise host-bound `token`, `basic`, and `headers` secret shapes with test values. Confirm host matching and atomic replacement in the CLI and UI after a `409` conflict.
   - Use an approved test redirect between two controlled hosts to confirm that credentials stay scoped to the original host.

## Track I. Incident response through a verified pull request

Simulate a regression in a disposable sandbox repository. Deliver the test alert through Slack or the configured webhook. Prepare the Notion runbook and identify the GitHub source repository.

1. Match the alert to the parent fleet activation and turn. Capture the trigger ID.
2. Have cooperating subagents inspect logs, metrics, and recent GitHub changes. Read the Notion runbook and search public documentation when relevant. Record updates in the approved Slack incident thread.
3. Ask the parent to summarize the cause and propose a decision. Review the Pushover and Slack briefing with Indy. Pause at the approval gate before any high-impact action.
4. When Indy approves a fix, check out the test repository in Firecracker and fix the repro. Add a regression test and run the repository suite.

   Push the branch and open the pull request with evidence. Leave it open for Indy's merge decision.
5. Share the pull request link in the approved Slack and Notion destinations. Set the agreed follow-up timer and confirm its fire. Save the approved incident facts for the follow-up fleet turn.

## Launch readiness report

- Give each track a pass, fail, or pending result. Include observed effects, timestamps, run IDs, and links.
- Report soak duration, completed runs, failure rate, peak memory, disk space, database connections, and p50, p95, and p99 latency.
- List P0 launch blockers, P1 fixes before general availability, and P2 follow-ups. Include reproduction steps and the next owner action.
