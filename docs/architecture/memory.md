---
type: explanation
audience: contributor
verified: 2026-11-25
product_version: 0.90.0
executable: false
---

# Memory: what a fleet remembers across runs

> Read this when you ask what a fleet remembers, who can read it and when it is lost. Parent: [`README.md`](./README.md) · User-facing: [docs.agentsfleet.net/memory](https://docs.agentsfleet.net/memory).

## What it is

Fleet memory holds notes and facts that a fleet can use across runs.
The fleet can save notes with `memory_store`. When extraction is enabled, a background worker can also save facts from completed turns.

Postgres stores each entry's key, content and category in one `memory.entries` row.

| Fact | Value | Source |
|---|---|---|
| Owner of a row | One fleet, its writer, inside that fleet's workspace | `20261108124700_memory_entries.sql` |
| Unique key | `(fleet_id, key)`; a store under an existing key replaces it | `uq_entries_fleet_id_key` |
| Database role | `memory_runtime`, with no grant outside the `memory` schema | `20261108120100_roles_and_privileges.sql` |
| Load window | 256 KiB of the fleet's own entries (`LOAD_WINDOW_BYTES`) | `af_wire::memory` |
| Shared window | A quarter of that, 64 KiB, of other fleets' shared entries (`LOAD_SHARED_BYTES`) | `af_wire::memory` |
| Capture cadence | Every five completed tool calls, plus the final deltas in the run's report | `afd_fleet::policy::context` |
| `daily` retention | No automatic expiry | `afd_memory::window` |
| Search and extraction | `PgHybridBackend` on Postgres 19 combines text search with matching by meaning | `afd_memory::backend::hybrid`, `afd_memory::ingest` |
| Entry count cap | None | `afd_memory::window` |

## Why it exists

A run is short-lived compute, and the runner keeps nothing between runs.
A fleet still has to remember its owner, its deploy target and its standing rules.
So memory lives behind `agentsfleetd`, and the runner loads it into each run and sends changes back.

## How it behaves

### Scope and sharing

Each entry belongs to one fleet in one workspace.
Only fleets with **Read shared memories** in that workspace can read another fleet's shared entries.
Each entry names its writer, and only the writer can replace or remove it.

**Share memories** affects two kinds of entries.

- **Notes** stay private unless the writer has permission to publish and sets `visibility: shared` in the `memory_store` call.
- **Extracted facts** inherit the writer's sharing setting when the daemon queues the turn for extraction.

Both settings start off. A person with `fleet:write` can change them with `PATCH F/memory-access`, where `F` is `/v1/workspaces/{workspace_id}/fleets/{fleet_id}`.
The corresponding columns on `fleet.fleets` are `memory_reads_workspace` and `memory_publishes_workspace`.

The daemon derives `fleet_id` from the run it issued, never from the client.
`afd_fleet`'s `RunService::load` and `RunService::capture` refuse a runner that holds no live run on that fleet.

### Isolation

Memory sits in its own `memory` schema behind the `memory_runtime` Postgres role.
The daemon's `api_runtime` role takes it with `SET LOCAL ROLE memory_runtime` inside each memory transaction, and Postgres restores the role at commit or rollback.
The role isolates storage; workspace access and the sharing grants decide who reads what.

`fleet_id` references `fleet.fleets` with `ON DELETE CASCADE`, so deleting a fleet erases its memory.
Postgres checks that cascade with the table owner's authority, which grants `memory_runtime` nothing on `fleet.fleets`.

### Categories and the load window

| Category | Loaded how | Expires |
|---|---|---|
| `identity` | First, newest first, and pinned under `## Identity` | Never; a person removes it |
| `rules` | First, newest first, and pinned under `## Standing rules` | Never; a person removes it |
| `core` | First, newest first, and pinned under `## Pinned memory` | Never; a person removes it |
| `note` | The default when a call names no category; windowed by recency | Never; replaced by a store under its key |
| `daily` | Newest first, after pinned entries | Never |
| `semantic` | Recent facts under `## Relevant memory` | The worker can update or remove a fact when later information contradicts it |
| `conversation` and any custom name | Windowed by recency | Never |

The daemon selects pinned entries first, then fills the remaining space with recent entries from other categories.
Within each group it starts with the newest entry and stops at the first one that exceeds the remaining budget.
If the fleet has entries, the daemon loads at least one, even if that entry alone exceeds the budget.

If pinned entries fill the window, older pinned notes can drop out of the prompt.
Entries outside the window stay in Postgres and remain searchable.

### The four tools

The memory tools run in the runner's supervisor, never in the sandbox.

| Tool | What it does |
|---|---|
| `memory_store` | Writes a key under a category, `note` by default; an existing key is replaced |
| `memory_recall` | Searches loaded entries for text in keys and content, ignoring case and returning key matches first |
| `memory_list` | Lists the loaded entries, optionally one category |
| `memory_forget` | Hides a key for the rest of the current run only |

If the local search returns fewer matches than requested, the runner can ask the daemon to search beyond the window.
It can call `POST /v1/runners/me/runs/{run_id}/memory/recall` up to three times per run (`RECALL_MISS_CAP`).

### How memory travels with a run

```text
assign run ──► run payload carries the fleet's window (run.memory)
                  │  (absent when the read failed: the runner calls
                  │   GET /v1/runners/me/runs/{run_id}/memory itself)
                  ▼
supervisor seeds afr_memory::Loaded (in memory, no disk file)
                  │
every 5 tool calls ──► POST /v1/runners/me/runs/{run_id}/memory
                  │
report ──► final changes ──► daemon saves memory, then records the result
```

The daemon saves a report's final memory changes in a separate transaction before it records the result.
If that save fails, the daemon logs `memory_capture_failed` and still records the result.

### Why one fleet's memory has one writer at a time

Chat and task runs can overlap on the same fleet.
When a run saves notes, the daemon locks the fleet row and reads the sharing permissions.
It skips any request to share a note if the fleet lacks permission to publish.

The daemon checks the run's fencing token before and after writing the entries.
If another run has replaced it, the transaction rolls back.

### What reaches the model

The prompt builder groups the fleet's loaded `identity`, `rules` and `core` entries after the [fixed prompt text](./capabilities.md#the-fixed-prompt).
It lists `semantic` facts separately under `## Relevant memory` and omits empty headings.
The model reads other categories and other fleets' shared entries through the memory tools.

Pinned entries count against the model's context window.
To delete a saved entry, use **Saved memories → Forget** or `DELETE F/memories/{key}`.
The commands `agentsfleet fleet memory list` and `agentsfleet fleet memory search` are read-only.

### Slack threads

Memory belongs to a fleet, never to a Slack thread.
A mention runs with its fleet's memory like any other turn, and [Slack mentions](./slack_mentions.md#how-a-mention-is-routed) owns the routing, including the channel with no subscriber.

### Native Postgres 19 `pgvector` + `GIN` hybrid memory

At run start, the daemon reads the memory window from Postgres in one query without calling a provider.
For a wider search, `PgHybridBackend` can match words and meaning within the fleet's permitted entries.
It combines full-text matches (`GIN` on `tsvector`) and similar vectors (`pgvector` cosine distance) using reciprocal rank fusion.

The backend reads `api_key` from `memory-openai` in the platform administrator's workspace vault.
`playbooks/lib/platform_secret_sync.sh memory-openai` updates the key without a daemon restart.
`agentsfleetd.toml` holds optional settings under `[memory.hybrid]`.

Without a configured key, the daemon uses full-text search and skips extraction for new turns.
If the embedding request fails or times out, the daemon logs `memory_backend_degraded` and uses full-text search.

With extraction enabled, the daemon queues a turn only after it records a `processed` result with a nonempty answer.
`af_secrets::Scrub` removes known static workspace secrets from the request and answer before the daemon queues them in `memory.ingest_jobs`.
The queue ignores duplicate entries for the same fleet and turn.

`IngestWorker` checks `claimed_at` when it records the outcome of each job.
By default it asks `gpt-4.1-nano` through `/chat/completions` which facts to add, update or delete.
It calls `/embeddings` with `text-embedding-3-small` for new or changed facts.

Deleting a fleet or workspace removes its entries and queued jobs through `ON DELETE CASCADE`.
If deletion finishes first, the worker drops the pending insert when Postgres returns `23503`.

### Limits

- A new fleet is a new `fleet_id` with empty memory; continuity needs the same fleet, or the read grant on shared memory.
- The only scopes are fleet-private and workspace-shared; there is no account-wide memory.
- Postgres is the only store; no vendor memory store is built.
- After a runner crash, changes since the last successful save can be lost.
- Shared memory lets one fleet plant a fact another trusts; the recorded writer keeps each shared entry traceable.

## Related

- [`context_lifecycle.md`](./context_lifecycle.md): conversation compaction, which is separate from memory.
- [`thread_model.md`](./thread_model.md): the turns a chat reads back on every run.
- [`checkpoints.md`](./checkpoints.md): how a replacement run resumes a turn.
- [`capabilities.md`](./capabilities.md): why pinned memory is advisory, never enforcement.
- [`runner_fleet.md`](./runner_fleet.md): the runner plane memory travels over.
