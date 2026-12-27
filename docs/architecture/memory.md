---
type: explanation
audience: contributor
verified: 2026-12-27
executable: false
---

# Memory: what a fleet remembers across runs

A fleet saved the release branch yesterday. Why does it need to look it up again?
The database can hold more notes than a run loads, and only some categories go straight into the prompt.

## What it is

Fleet memory holds notes and facts across runs.
A fleet can save a note with `memory_store`.
When extraction is on, a background worker can also save facts from completed turns.

Postgres stores each entry's key, content and category in one `memory.entries` row.
For example, a fleet could store `release` under the key `deploy_branch`.
Writing `staging` under the same key replaces the earlier value.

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

A different runner might handle the next deployment.
To make the saved branch available there, `agentsfleetd` keeps the fleet's memory in Postgres.
Each run loads a selection of entries and sends changes back to the daemon.

## How it behaves

### Scope and sharing

Open **Fleet actions → Saved memories** to see what the fleet remembers.
Choose **Show more memories** to load older entries.

The **Share memories** switch lets this fleet use other fleets' shared memories and share new memories in the same workspace.
Turning it off stops both actions and leaves existing entries unchanged.
Fleets with one permission keep it until someone changes the setting.

The API tracks the two permissions separately.
Only fleets with read access can use another fleet's shared entries.

Each entry names its writer, and only the writer can replace or remove it.
A fleet with publish access can share new entries.

- To share a note, the writer must also set `visibility: shared` in the `memory_store` call.
  Otherwise, the note stays private.
- Extracted facts inherit the writer's sharing setting when the daemon queues the turn for extraction.

Both permissions are off by default.
A person with `fleet:write` can change them with `PATCH F/memory-access`, where `F` is `/v1/workspaces/{workspace_id}/fleets/{fleet_id}`.
The `fleet.fleets` columns `memory_reads_workspace` and `memory_publishes_workspace` control reading and publishing respectively.

The daemon uses the `fleet_id` from the run it issued and ignores any fleet identifier supplied by the client.
In `afd_fleet`, `RunService::load` and `RunService::capture` require the runner to hold a live run on that fleet.

### Isolation

Postgres limits the `memory_runtime` role to the `memory` schema.
Within each memory transaction, the daemon switches from `api_runtime` with `SET LOCAL ROLE memory_runtime`.
Postgres restores the original role when the transaction commits or rolls back.

The daemon checks workspace access and sharing permissions to decide who can read individual entries.
Deleting a fleet also deletes its memory because `fleet_id` references `fleet.fleets` with `ON DELETE CASCADE`.
Postgres uses the table owner's authority for this deletion, so `memory_runtime` needs no access to `fleet.fleets`.

### Categories and the load window

The load window is the set of entries the daemon sends to a run.
A fleet gets 256 KiB for its own entries and a separate 64 KiB for shared entries from other fleets.
Pinning an entry gives it priority within that limit.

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

If pinned entries fill the window, even an older pinned note may drop out of the prompt.
Entries outside the window stay in Postgres and remain searchable.
The `daily` name alone never makes a note expire.

### The four tools

The runner's supervisor handles all four tools outside the sandbox.

| Tool | What it does |
|---|---|
| `memory_store` | Writes a key under a category, `note` by default; an existing key is replaced |
| `memory_recall` | Searches loaded entries for text in keys and content, ignoring case and returning key matches first |
| `memory_list` | Lists the loaded entries, optionally one category |
| `memory_forget` | Hides a key for the rest of the current run only |

If the release branch is missing from the loaded notes, `memory_recall` can still find it.
When local search returns fewer matches than requested, the runner can ask the daemon to search beyond the window.
It calls `POST /v1/runners/me/runs/{run_id}/memory/recall` once for each such lookup, as often as the run needs.

If the daemon does not answer, the fleet reads the local matches and that the search could not be completed.

Use `memory_forget` to hide a key for this run only.
To delete the saved entry, use **Saved memories → Forget** or `DELETE F/memories/{key}`.
The commands `agentsfleet fleet memory list` and `agentsfleet fleet memory search` are read-only.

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

Each run has a fencing token that proves it still owns its turn.
The daemon checks the token before and after writing entries.
If a replacement run has taken over, the daemon rolls back the transaction.

### What reaches the model

After the [fixed prompt text](./capabilities.md#the-fixed-prompt) and tool guidance, the builder groups the fleet's loaded `identity`, `rules` and `core` entries.
It lists `semantic` facts separately under `## Relevant memory` and skips empty headings.
Pinned entries count against the model's context window.

If the fleet saved `deploy_branch` as a `note`, the model needs a memory tool to read it.
The same rule applies to other fleets' shared entries.

### Slack threads

A Slack mention uses the receiving fleet's memory, just like any other turn.
The Slack thread has no memory of its own.
The [mention routing rules](./slack_mentions.md#how-a-mention-is-routed) also cover channels with no subscriber.

### Native Postgres 19 `pgvector` + `GIN` hybrid memory

At run start, the daemon reads the memory window from Postgres in one query without calling a provider.
For a wider search, `PgHybridBackend` ranks permitted entries in two ways.

1. A Postgres `GIN` index on `tsvector` finds entries that match the search words.
2. An embedding represents the meaning of a text as a list of numbers, or vector.
   `pgvector` compares these vectors using cosine distance to find similar meanings.

The backend combines the two lists using reciprocal rank fusion.
An entry gains more points for ranking near the top of either list.

The backend reads `api_key` from `memory-openai` in the platform administrator's workspace vault.
`playbooks/lib/platform_secret_sync.sh memory-openai` updates the key without a daemon restart.
`agentsfleetd.toml` holds optional settings under `[memory.hybrid]`.

Without a configured key, the daemon uses full-text search and skips extraction for new turns.
If the embedding request fails or times out, the daemon logs `memory_backend_degraded` and uses full-text search.

With extraction enabled, the daemon queues a turn only after it records a `processed` result with a nonempty answer.
`af_secrets::Scrub` removes known static workspace secrets from the request and answer before the daemon queues them in `memory.ingest_jobs`.
The queue ignores duplicate entries for the same fleet and turn.

By default, `IngestWorker` asks `gpt-5.4-nano` through `/chat/completions` which facts to add, update or delete.
The model reads the whole turn.
The facts the fleet holds fill the rest of the request, related ones first, up to 272,000 bytes (`LLM_INPUT_MAX_BYTES`).

The daemon finds the related facts from the first 8,192 bytes of the turn.
The provider counts both limits in tokens, and a token is at least one byte ([row ME05](./config_reference.md#memory)).

For new or changed facts, the worker calls `/embeddings` with `text-embedding-3-small`.

One turn makes at most three provider calls, each with `ingest_timeout_ms` to answer.
The worker holds the turn for all three and a minute more, so no other replica pays for the same turn.
Before recording the outcome, the worker checks `claimed_at` to confirm it still owns the job.

A failed job stays in the queue, and each wait before the next try is twice the last, starting at two seconds.
There is no limit on tries, so a long outage delays a turn's memory instead of losing it.

The worker gives up on a turn in four cases only.

- The provider refused the turn's own content.
- The provider sent a reply nothing can read.
- Postgres refused the turn's own data.
- The queued turn itself cannot be read.

Any other failure, a database failover included, is tried again.

A wrong embedding model is the setup's fault, not the turn's, so its turns wait too.
The log line `memory_backend_degraded` then says how many numbers came back (`vector_length`) and how many memory needs (`vector_needed`).

Each fact is dated when its turn settled, and a turn saved late never changes a fact that a later turn wrote.

A forgotten fact stays forgotten.
When a person forgets an entry, or a newer turn deletes one, its text joins every turn that settled earlier and is not saved yet.
The model is told not to add that fact again, and to delete it if it is there.

A turn being saved at that moment is saved once more, because the change moves its `claimed_at` on.

When a turn is saved, the worker reads the fleet's publish grant again.
A turn queued before sharing was turned off therefore stays private.
A grant that cannot be read puts the turn back to be tried again.

The provider can also turn a key away.
This happens when the key's account has no credit (`insufficient_quota`).
It also happens when the provider refuses the key, with any 401 or with a 403 that names the key.

The daemon then holds back every call under that key for five minutes and sends one to ask again.
The next call uses a changed key at once; a turn already put back waits out its five minutes.
Until a call succeeds, recall uses full-text search and queued turns wait without spending a try.

`agentsfleet_memory_unsaved_turns` counts the turns still queued after a failed save, read after every pass of the worker.
Its alert fires only while the newest save attempt failed.
That is read from `agentsfleet_memory_last_failed_save_seconds` and `agentsfleet_memory_last_save_seconds`.

Both times are read over two days, so a restart does not change the answer.
One save that works clears the alert, so a backlog waiting for its retries after an outage raises none.

Deleting a fleet or workspace removes its entries and queued jobs through `ON DELETE CASCADE`.
If deletion finishes first, Postgres returns `23503` because the owner no longer exists.
The worker drops the pending insert.

### Limits

- A new fleet starts with a new `fleet_id` and empty memory.
  To reuse earlier notes, keep the same fleet or give the new fleet permission to read shared entries.
- The fleet can keep entries private or share them within its workspace.
  There is no account-wide memory.
- Postgres is the only memory store.
- A runner crash can lose changes since the last successful save.
- Another fleet can publish a misleading fact.
  Check the writer on a shared entry before trusting it.

## Related

- [Architecture index](./README.md) and [memory for users](https://docs.agentsfleet.net/memory)
- [How the runner summarizes long conversations](./context_lifecycle.md)
- [Which turns a chat reads back](./thread_model.md)
- [How a replacement run resumes a turn](./checkpoints.md)
- [Why pinned memory cannot grant permissions](./capabilities.md)
- [How the runner and daemon exchange data](./runner_fleet.md)
