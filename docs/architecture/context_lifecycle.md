---
type: explanation
audience: contributor
verified: 2026-11-25
product_version: 0.90.0
executable: false
---

# Context lifecycle: compacting a conversation near the model's window

> Read this when a fleet's run approaches the selected model's context window. Parent: [`README.md`](./README.md) · User-facing: [docs.agentsfleet.net/concepts/context-lifecycle](https://docs.agentsfleet.net/concepts/context-lifecycle).

## What it is

Compaction makes room in the model's next request by replacing older messages with a summary.
The original messages stay in the chat.
The `af_context` crate chooses which messages to include, and the runner asks the model to summarize them.

| Fact | Value | Source |
|---|---|---|
| Compaction fires at | 90 percent of the window, or earlier when input plus reserved output passes 95 percent | `af_context::window` |
| History read in pages of | 64 complete groups | `af_context::plan` |
| Recent groups kept verbatim | Up to 2 | `af_context::plan` |
| Summary output | At most 2,048 tokens; at most 32,768 bytes after validation | `af_context::summary` |
| Saved summaries | One `thread.compactions` row per thread | `20261108123655_thread_compactions.sql` |
| Who saves one | A fresh fleet chat's root run, through `context_save` | `afr_agent` loop context |

A group is one complete exchange: an assistant message with its tool results, or one authored message.

## Why it exists

A fleet chat can run for weeks, and no model window holds all of it.
Cutting old messages by count loses decisions and breaks tool call and result pairs.
The summary gives the model room to continue working with its tools.

## How it behaves

### Deciding to compact

```text
history + fixed prompt + pinned memory + current request
                        │
            measure the provider request
                        │
                fits the window? ──yes──► send the model call
                        │ no
                        ▼
    summarize an older prefix of groups (one model call, tools off)
                        │
       validate ──► save under the run's fence (fleet chat only)
                        │
                        └──► measure again, then send
```

The planner checks every physical request: ordinary turns, tool continuations and summary calls.
After a summary is published, it measures the shorter request again before sending it.

### Producing a summary

The planner reads history oldest first, in pages of 64 groups, and never splits a group.
At the end of history, it keeps up to two recent groups verbatim and summarizes an older prefix.
At least one group must go into the summary.

Selection follows time order; nothing ranks messages by keyword or importance.

If the summary request itself is too large, the planner halves the prefix until it fits.
Groups left out stay in the original history for the next compaction.
If no complete group fits, preparation returns a window error and sends nothing.

The selected conversation model gets one request with tools turned off and fixed instructions from `af_context`'s summary module.
The input quotes the previous summary and the selected groups as JSON.
The instructions ask for the goal, constraints, decisions, completed work, remaining work and exact references, with open failures kept.

The reply must hold only the expected JSON fields and pass validation.
A partial reply, a tool call, a malformed summary or missing usage publishes nothing.
Validation proves shape and source identity, and a summary can still drop a relevant fact.

### Measuring tokens

`guffbolt_ai::wire::input_tokens` estimates one token for every two UTF-8 bytes, rounded up (`BYTES_PER_TOKEN`).
The estimate covers the serialized request each provider's wire sends, including tools and replay data.
It runs locally for every provider and model: no tokenizer and no count request.

The estimate only decides fit; provider-reported usage is what the payer is charged.
The `model_input_calibration` trace records each call's estimate beside the provider's reported input.

### What the model sees after compaction

The summary goes in as untrusted conversation data, before the retained groups and the current request.
The fixed prompt text, the pinned memory and the current request are never summarized.
Image blocks in retained tool results stay; native replay recorded before the new prefix is dropped.

### Where a summary is saved

Only a fresh fleet chat's root run can reuse or update the thread's summary.
A [durable task](./durable_tasks.md) starts with its own objective.
When the task resumes, it reads its saved conversation and takes in new instructions accepted for that task.

The daemon includes the result of its summary lookup in the chat assignment.
If the lookup fails, the runner tries again with `context_load`.
If the read fails, the runner keeps new summaries in memory for this run only.

The runner reuses the summary only if the fleet, model settings, context window and fixed prompt match.
It skips the turns that a matching summary covers.
If you change the model, the runner starts from the original turns.

When a summary covers more complete turns, the runner calls `context_save` with the expected `resource_version`.
The daemon saves it only if the version still matches and the run still holds the thread.
A stale run fails with `RUN_STALE_FENCING_TOKEN`.

For other save failures, the runner logs the error and keeps later summaries in memory for this run only.
The checkpoint store lives in `afd_turns`'s `context` module, and the row is deleted with its thread.

### What a person sees

The runner sends `context_progress` on the fleet's activity stream, with a generation and one of three states.

| State | Label in the browser |
|---|---|
| `summarizing` | Compacting context · This can take a few minutes |
| `resuming` | Context compacted · Continuing… |
| `interrupted` | Context compaction interrupted. |

The browser takes notices only for a known running message and ignores older generations.
Reconnect, cancellation or completion clears the label, and reply text replaces it.
Summary text never reaches the browser.

### Traces

`af_context::Trace` opens a `context.compact` span around each summary and its save.
The events are `context_compaction_started`, `context_compaction_completed` and `context_compaction_failed`; completion is recorded only after the save commits.
They carry the operation identifier, generations, group count, reserved output, elapsed time and error code, never prompts or summary text.

## Limits

- Compaction spends model calls and output tokens, metered like any other call; a refused save keeps its charge.
- The payer's balance, output limits and a person's Stop still end work.
- If the request still exceeds the window after compaction, the runner stops before sending that request.
- The byte estimate is not an upper bound.
  Text that a model's vocabulary splits into more than one token per two bytes can pass its window first.
- Saved summaries are ordinary database JSON, not encrypted per document.
- Debug output omits summary contents, but ordinary strings holding conversation text are not wiped on release.
- A summary cannot select a pull request, authorize a write or prove a remote action finished.
- Compaction does not depend on the sandbox engine.

## Related

- [`memory.md`](./memory.md): saved facts across runs, separate from summaries.
- [`runner_execution.md`](./runner_execution.md): the chat history each run carries.
- [`runner_fleet.md`](./runner_fleet.md): steering, and how a message folds into a live run.
- [`durable_tasks.md`](./durable_tasks.md): how a task's run resumes from a checkpoint.
- [`../reviews/pr784-tokenizer-evaluation.md`](../reviews/pr784-tokenizer-evaluation.md): the token-counting comparison.
