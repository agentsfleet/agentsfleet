---
type: explanation
audience: contributor
verified: 2026-12-11
product_version: 0.110.0
executable: false
---

# How `agentsfleet` fits together

Start here to trace a release from a failing test to the first checks in production.
The [index](./README.md#pages) names the page that owns each topic, and [docs.agentsfleet.net/concepts](https://docs.agentsfleet.net/concepts) states the same model for a user.

## What it is

`agentsfleet` runs AI agents, called fleets, that wake on events and keep working after a person leaves.
A fleet is one chat plus its memory, its approved access and its wake-ups.
A person's first message, in the browser or the terminal, creates the fleet, its thread and its first turn.

`agentsfleetd` serves the API, assigns work and manages storage.
`agentsfleet-runner` runs the agent loop, calls the model and manages the sandbox.
The browser app and the `agentsfleet` command line talk only to `agentsfleetd`.

| Question | Answer |
|---|---|
| What holds durable facts? | Postgres, every one of them |
| What carries live signals? | Core NATS, a cluster in one region, storing nothing ([deployment](datastore_scaling.md#deployment)) |
| What wakes a fleet? | A person's message, a schedule, a signed webhook, or a connected app event (GitHub, Slack, Linear, Jira, Zoho Desk) |
| Can a fleet answer during a repair? | Yes. Each task has its own execution lane. The chat can run alongside it. |
| What can a fleet touch? | The published tools, connected workspace integrations, custom static secrets, enabled remote HTTPS MCP servers (when `allow_all` is on), and its configured network posture |

## Why it exists

Operational work outlives the prompt that started it.
It needs durable state, evidence from real systems and a person's approval before risky steps.
The runtime stores progress and enforces access rules. The conversation tells the fleet what to do next.

## How it behaves

### A software factory in practice

A release is ready when the team can show that the change works. A green build alone cannot tell you whether customers can export their data.

Imagine the export service times out on a file with 50,000 rows. You give a fleet this job.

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

Tell the fleet which revision reached production. You can also have your deployment pipeline send a [signed webhook](connectors.md#webhook-signing-recipes).
The GitHub App ignores `deployment_status` events.

> Check the export service every five minutes for six checks. Use the approved test data. Report any timeout with the release ID and elapsed time.

Give the fleet read access to the relevant service or monitoring tool. Verify the [schedule](data_flow.md#schedules) and check the first result.
If the service refuses access, the fleet needs help. A missing result tells you nothing about service health.

#### When the first check passes and the second fails

Keep the schedule separate from the repair task. Finishing the task leaves the schedule free to catch a later regression.

The watching fleet can send the failing example to another fleet for investigation. The second fleet can send its findings back.
Start a new repair for the regression, then repeat the same test after the next deployment.
The six checks end the watch unless someone schedules more.

The [`release-scout` test fleet](../../tests/fixtures/fleets/release-scout.json) exercises scheduled work, webhook delivery, delegation and status reporting from GitHub to Slack.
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

Threads, turns, runs, items, outbound deliveries and usage are all Postgres rows.
Core NATS carries only signals; [datastore scaling](datastore_scaling.md#when-a-signal-is-lost) lists each subject and what its loss costs.
Runners never reach either store; each runner host holds one stream to a replica, and work is pushed down it.

### The design rules

- **Incoming work.** The daemon queues turns in `exec.inbox`. Each turn records its source so you can tell who asked for the work.
- **One attempt per lane.** The [scheduler](thread_model.md#execlanes-and-runnerparks) assigns each chat, task or subagent lane to one runner at a time.
- **Behaviour comes from words.** The prompt is fixed text, the conversation and the fleet's pinned memory.
- **Access.** Each run uses the fleet’s current permissions and network settings. A prompt cannot grant access to a repository.
- **Secrets stay outside the model.** The runner swaps `${secrets.NAME.FIELD}` for the value at send time, outside the sandbox.
- **Human pauses are explicit.** `ask_user`, revoked-grant re-requests, and fleet-originated access requests raise a card in Postgres; the turn waits, and an answer resumes it.
- **Context fits the model.** Near the model's window, compaction summarizes older history and keeps the prompt, pinned memory and tools.

## Limits

Each limit has one owner page:

- Signal loss, bus gaps and the lost wake are in [datastore scaling](datastore_scaling.md#when-a-signal-is-lost).
- A viewer that misses frames is in [watching a fleet](data_flow.md#watching-a-fleet), and a dead run holder is in [data flow's limits](data_flow.md#limits).
- Access that a message or pinned memory cannot grant is in [user flow](user_flow.md#access).
- Hybrid semantic (`pgvector`) and full-text (`GIN`) memory recall, plus asynchronous fact compounding, are in [memory](memory.md).

## Related

- [Product thesis](../product/thesis.md): who `agentsfleet` is for, why it exists and what it deliberately does not do.
- [Fixture fleets](../../tests/fixtures/fleets/README.md): prime acceptance fleets covering the product paths.
- [Data flow](data_flow.md): follows one turn through the stores.
- [Architecture index](README.md#pages): which page owns each topic.
