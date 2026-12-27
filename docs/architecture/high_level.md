---
type: explanation
audience: contributor
verified: 2026-12-27
executable: false
---

# How `agentsfleet` fits together

The daemon saves work in Postgres and assigns it to runners. A fleet can respond to commits and timers after you close the browser.

## What it is

Your first message creates a [fleet](user_flow.md#what-a-fleet-is-made-of) with its own chat and memory.
The dashboard and command line send requests to `agentsfleetd`.
The runner uses [Guffbolt](../../rustd/guffbolt/GUIDE.md) to call the model, checks tool requests and runs commands in a sandbox.

| Question | Answer |
|---|---|
| Where can I find the last saved result? | Postgres stores messages, attempts, results and charges. |
| What carries live signals? | Core NATS sends live messages within one region. It keeps no history. ([deployment](datastore_scaling.md#deployment)) |
| What wakes a fleet? | A person's message, a schedule, a signed webhook, or a connected app event (GitHub, Slack, Linear, Jira, Zoho Desk) |
| Can a fleet answer during a repair? | Yes. The chat and the repair use separate queues called lanes. They can run at the same time. |
| What can a fleet touch? | Its tools, unrestricted account apps and host-bound workspace secrets. The network policy limits destinations. Remote Model Context Protocol (MCP) servers require `allow_all`. |

## Why it exists

The person who reported an export timeout may leave before the fix ships. The fleet can keep the failing input, tested commit and deployed version across runs.

## How it behaves

### A software factory in practice

Imagine that a file with 5,000 rows exports in seconds. A file with 50,000 rows times out.
Give the fleet a goal and a clear stopping point.

> Fix the timeout. Test the same file. Show me the patch and the checks before I deploy.

| Step | Who acts | Evidence to look for |
|---|---|---|
| Reproduce | The fleet asks a test agent to run the export with a test file. | The failing test names the file size and the timeout. |
| Repair | A durable task prepares a patch. The daemon can publish it to an eligible pull request. | The pull request shows the new commit. |
| Verify | The task follows checks on that commit. A failed check gives the fleet another problem to investigate. | The test passes on the same input. The required checks pass on the same commit. |
| Release | Your team reviews the change and deploys through its release pipeline. | The deployment record identifies the commit and environment. |

The [publisher](durable_tasks.md#publishing-to-a-pull-request) needs permission to update the branch. It cannot merge or deploy. A fleet you [ask for help](user_flow.md#talking-to-it) uses its own permissions.

#### When someone pushes another commit

A push to an open pull request can produce a GitHub `pull_request` event with action `synchronize`.
A [subscribed fleet](run_flow.md#6-the-next-push) can review the new change. A passing result on the previous commit cannot prove the new one works.

The GitHub App filters events from repair branches to avoid starting another investigation.
A [task waiting for checks](durable_tasks.md#how-a-task-runs) can still receive results for its own patch.

#### After you deploy

Tell the fleet which revision reached production. You can also have your deployment pipeline send a [signed webhook](apps.md#webhook-signing-recipes).
The GitHub App ignores `deployment_status` events.

> Check the export service every five minutes for six checks. Use the approved test data. Report any timeout with the release ID and elapsed time.

Give the fleet read access to the relevant service or monitoring tool. Verify the [schedule](data_flow.md#schedules) and check the first result.

If the service denies access, restore read access and try again. A missing result tells you nothing about service health.

#### When the first check passes and the second fails

Keep the schedule separate from the repair task. Finishing the task leaves the schedule free to catch a later regression.

The watching fleet can ask another fleet to investigate the failing example and report back.
Start a new repair for the regression, then repeat the same test after the next deployment.
The six checks end the watch unless someone schedules more.

The [`dispatcher` fixture](../../tests/fixtures/fleets/dispatcher.json) sets timers, registers `owl-post` and asks `scout` for a reply. Its release task reads GitHub and reports to Slack.
The example above combines these capabilities with a team's own tests, release pipeline and monitoring access.

### The pieces

```text
   browser, command line, webhooks
             |  HTTPS
             v
 +-----------------------+   signals, at most once   +---------------------------+
 | agentsfleetd replicas |<------------------------->| core NATS                 |
 | API, runs, reports    |                           | a cluster, one region     |
 |                       |                           +---------------------------+
 |                       |
 |                       |   facts, in transactions  +---------------------------+
 |                       |<------------------------->| Postgres                  |
 +-----------------------+                           | every durable fact        |
             ^                                       +---------------------------+
             |  one push stream per runner host
             v
 +-----------------------+
 | agentsfleet-runner    |
 | agent loop, sandboxes |
 +-----------------------+
```

Postgres records conversations, incoming messages, attempts, tool calls, deliveries and usage.
Core NATS tells services when to look for new work. See [what happens if a signal goes missing](datastore_scaling.md#when-a-signal-is-lost).

Each runner keeps a single connection to a daemon replica.
The daemon sends work over that connection. The runner connects to neither Postgres nor NATS.

### The design rules

- **Incoming work.** The daemon queues turns in `loops.active_turns`. Each turn records its source so you can tell who asked for the work.
- **One attempt per lane.** The [scheduler](thread_model.md#loopsthreads-and-runnerparks) assigns each chat, task or subagent lane to one runner at a time.
- **Instructions.** The model sees the fleet’s instructions, conversation and pinned memory.
- **Access.** The runner enforces the fleet’s permissions and network settings. A prompt cannot grant access to a repository.
- **Secrets.** The runner's egress guard attaches sign-in headers by destination host just before sending `http_request`. This happens outside the sandbox; the model sends plain requests and never sees credential bytes.
- **Questions and approvals.** The daemon saves a card for `ask_user` and access requests that require a decision. A reply resumes the work.
- **Long conversations.** The runner summarizes older history as the request approaches the model’s input limit. It keeps the instructions, pinned memory and tools.

## Limits

- [What happens if the scheduler misses a signal?](datastore_scaling.md#when-a-signal-is-lost)
- [How does the dashboard catch up after losing a connection?](data_flow.md#watching-a-fleet)
- [What happens if a runner stops mid-task?](data_flow.md#limits)
- [Why can’t a message grant access?](user_flow.md#access)
- [How does a fleet find and remember useful facts?](memory.md)

## Related

- [Product thesis](../product/thesis.md): who `agentsfleet` is for, why it exists and what it deliberately does not do.
- [Fixture fleets](../../tests/fixtures/fleets/README.md): prime acceptance fleets covering the product paths.
- [Data flow](data_flow.md): follows one turn through the stores.
- [Architecture index](README.md#pages): where to look next.
