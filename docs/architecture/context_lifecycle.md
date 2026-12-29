---
type: explanation
audience: contributor
verified: 2026-12-29
executable: false
---

# How the runner shortens long conversations

You can still see a failed test in chat after the runner replaces its output with a summary in the model's next request.

## What it is

A model's context window limits how much it can read and write at once.
As the conversation approaches that limit, the runner summarizes older messages to make room.
This process, called compaction, leaves the original messages in chat.

The `af_context` crate chooses which messages to include, and the runner asks the model to summarize them.

| Fact | Value | Source |
|---|---|---|
| Default threshold | 90% of the smaller of the model window and the provider’s `max_input_tokens`, when set. The run can request earlier summaries. | `af_context::window` |
| History read in pages of | 64 complete groups | `af_context::plan` |
| Recent groups kept verbatim | Up to 20,000 estimated tokens. The runner keeps the newest group if it fits. | `af_context::plan` (`RETAIN_RECENT_TOKENS`) |
| Summary output | The model's output allowance that still fits the physical window; no size cap beyond the protocol frame (`af_wire::protocol::MESSAGE_BYTES_MAX`) | `af_context::summary`, `af_context::plan` |
| Saved summaries | One `loops.compactions` row per thread | `20261108123655_loops_compactions.sql` |
| Who saves one | A fleet chat's root run, through the `context_load` and `context_save` stream verbs | `afr_agent` loop context |

A group keeps an assistant message together with all its tool results.
A single authored message also counts as one group.

## Why it exists

A fleet chat can run for weeks.
Dropping a fixed number of old messages could lose a decision or separate the test command from its output.
Summarizing whole groups leaves room for new tool calls.

## How it behaves

### Deciding to compact

```text
history + fixed prompt + pinned memory + current request
                        │
            measure the provider request
                        │
                below threshold? ──yes──► send the model call
                        │ no
                        ▼
    summarize an older prefix of groups (one model call, tools off)
                        │
       validate ──► save under the run's fence (fleet chat only)
                        │
                        └──► measure again, then send
```

The planner checks each request before it leaves the runner.
That includes ordinary turns, follow-ups with tool results and requests for summaries.
After compaction, the planner measures the shorter request again.

### Producing a summary

The planner reads history from oldest to newest in pages of 64 groups.
It selects at least one complete group for the summary and keeps the most recent groups in full, up to 20,000 estimated tokens.

The planner also limits recent history to half the space left below the threshold after counting fixed inputs.
The newest group stays even when it is larger, unless it alone would not fit the window.

If a summary request reaches 90% of the model’s input limit, the planner halves the group count until the request fits.
It leaves the rest intact for later compaction.
If no complete group fits, the planner returns a window error without sending a request.

The runner asks the conversation model for a summary with tools off and no reasoning effort override.
It quotes the previous summary and selected groups as JSON alongside fixed instructions from `af_context`.
If the connection drops, the runner can retry only before it receives any reply or usage data.

The instructions ask for the goal, constraints, decisions, completed and remaining work, exact references and unresolved failures.
The model must return only the expected JSON fields.
The runner rejects incomplete or malformed replies, tool calls and responses with missing usage data.

Validation checks the format and which conversation the summary covers.
It cannot tell whether the summary left out a detail like the failing test's exact output.

### When the provider says the request is too long

A provider can reject a request that passed the runner’s size check.
If the user has seen no reply, the runner treats the request as filling the window. It compacts the conversation and retries once.

A summary request refused for its length is planned once more over fewer groups.
Either way, a second refusal ends the turn and names the provider's status.

### When compaction fails

The runner reports provider errors the same way it does for ordinary calls.
A dropped connection is `transport_loss`, and a refusal names its status.
Other errors name the check that failed, such as `summary` for an invalid summary.

The guard is `window`, `stale`, `stale_fence`, `cancelled`, `summary`, `document` or `boundary`.
`agentsfleet fleet turns` shows it in the turn's failure detail.

### Measuring tokens

`guffbolt_ai::wire::input_tokens` estimates one token per four UTF-8 bytes, rounding up (`BYTES_PER_TOKEN`).
It measures the request in the format the provider receives, including tool definitions and data for replaying earlier responses.
The runner does this locally for all models without running a tokenizer or asking the provider to count tokens.

Four bytes per token can undercount JSON and non-Latin text. This estimate also omits image tokens.
After each call, the runner keeps the larger of its estimate and the provider's input count.

For a longer request, the runner adds the estimated cost of the new input.
For a shorter one, it scales the estimate by the same ratio as the previous correction.
See [`Load::measured`](../../rustd/crates/runner/afr_agent/src/loop/context/load.rs).

The estimate helps the planner decide whether the request fits.
The provider's reported usage determines the charge.
The `model_input_calibration` trace records both the estimate and the input count the provider reports.

### What the model sees after compaction

The runner puts the summary before the retained groups and the current request.
It treats the summary as untrusted conversation data.
The fixed prompt, pinned memory and current request stay intact.

Tool results that survive compaction keep their images.
The runner drops provider-specific data for replaying responses from before the new summary.

### Where a summary is saved

Only the main run for a new fleet chat turn can reuse or update the thread's summary.
A [durable task](./durable_tasks.md) starts with its own objective.
When the task resumes, it reads its saved conversation and takes in new instructions accepted for that task.

The daemon includes the result of its summary lookup in the chat assignment.
If the lookup fails, the runner tries again with `context_load`.
If the read fails, the runner keeps new summaries in memory for this run only.

The runner reuses the summary only if the fleet, model settings, context window and fixed prompt match.
It skips the turns that a matching summary covers.
If you change the model, the runner starts from the original turns.

When the summary covers more complete turns, the runner calls `context_save` with the `resource_version` it expects.
The daemon checks that version and the run's fence, a token that identifies the current owner of the thread.
A run that lost ownership gets `RUN_STALE_FENCING_TOKEN`.

If another error prevents the save, the runner logs it and keeps later summaries in memory for this run only.
The `context` module in `afd_turns` manages the saved summary.
Deleting the thread also deletes its summary.

### What a person sees

The runner sends `context_progress` on the fleet's activity stream.
Each notice includes a state and a generation number so the browser can tell which update is newer.

| State | Label in the browser |
|---|---|
| `summarizing` | Compacting context · This can take a few minutes |
| `resuming` | Context compacted · Continuing… |
| `interrupted` | Context compaction interrupted. |

The browser accepts notices only for a message it knows is running.
It ignores older generations and clears the label when the connection resumes, the run ends or someone cancels it.
Reply text replaces the label, and the summary itself stays out of the browser.

### Traces

`af_context::Trace` measures each summary and its save in a `context.compact` span.
Look for `context_compaction_started` and then `context_compaction_completed` or `context_compaction_failed`.
The runner records completion only after the database commits the save.

Events include the operation identifier, generations, group count, reserved output, elapsed time and error code.
`context_compaction_failed` also carries the refusing guard as `reason`.
They omit prompts and summary text.

## Limits

- A summary uses a paid model call and output tokens.
  The charge stands even if the daemon refuses the save.
- The payer's balance, output limits and **Stop** can still end the work.
- If the shortened request still exceeds the window, the runner stops before sending it.
- The estimate can be too low for the text a request adds since the last call.
  A single exchange too long for the model can be neither sent nor summarized, and the turn fails with the `window` guard.
- The database stores summaries as JSON without separate encryption for each document.
- Debug output omits the summary.
  Releasing the strings that held the conversation does not wipe their contents from memory.
- A summary cannot select a pull request, authorize a write or prove a remote action finished.
- Compaction does not depend on the sandbox engine.

## Related

- [Architecture index](./README.md) and [context lifecycle for users](https://docs.agentsfleet.net/concepts/context-lifecycle)
- [Facts that fleets save across runs](./memory.md)
- [Chat history in a run](./runner_execution.md)
- [How a new message can join a live run](./runner_fleet.md)
- [How a durable task resumes from a checkpoint](./durable_tasks.md)
- [Comparison of token counting methods](../reviews/pr784-tokenizer-evaluation.md)
