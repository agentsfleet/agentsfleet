---
type: explanation
audience: contributor
verified: 2026-12-11
product_version: 0.110.0
executable: false
---

# How `agentsfleet` fits together

Read this when you need the whole system in one picture, or the rules every other page assumes.
The [index](./README.md#pages) names the page that owns each topic, and [docs.agentsfleet.net/concepts](https://docs.agentsfleet.net/concepts) states the same model for a user.

## What it is

`agentsfleet` runs AI agents, called fleets, that wake on events and keep working after a person leaves.
A fleet is one chat plus its memory, its approved access and its wake-ups.
A person's first message, in the browser or the terminal, creates the fleet, its thread and its first turn.

`agentsfleetd` is the control plane: the API, the run assignment and the stores.
`agentsfleet-runner` runs the agent loop, its model calls and its sandboxes on a runner host; the daemon makes no model call.
The browser app and the `agentsfleet` command line talk only to `agentsfleetd`.

| Question | Answer |
|---|---|
| What holds durable facts? | Postgres, every one of them |
| What carries live signals? | Core NATS, a cluster in one region, storing nothing ([deployment](datastore_scaling.md#deployment)) |
| What wakes a fleet? | A person's message, a schedule, a signed webhook, or a connected app event (GitHub, Slack, Linear, Jira, Zoho Desk) |
| How many runs can a fleet have at once? | One |
| What can a fleet touch? | The published tools, connected workspace integrations, custom static secrets, enabled remote HTTPS MCP servers (when `allow_all` is on), and its configured network posture |

## Why it exists

Operational work outlives the prompt that started it.
It needs durable state, evidence from real systems and a person's approval before risky steps.
So the runtime keeps a small typed core for safety and durability, and leaves behaviour to the conversation.

## How it behaves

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

- **Every wake takes one path.** Each wake becomes a turn in `thread.turns`, stamped with its actor, such as `steer:<user>`, `cron:<schedule>` or `github-app`.
- **One run per fleet.** Assignment hands out a fleet's thread to one runner at a time, guarded by a fencing token.
- **Behaviour comes from words.** The prompt is fixed text, the conversation and the fleet's pinned memory.
- **Capability comes from grants and posture.** `agentsfleetd` builds each run's policy from the fleet row, connected workspace integrations/secrets (minus explicit per-fleet revokes), and its 3-posture egress setting (**Restrict**, **Packages**, **Allow all**).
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
