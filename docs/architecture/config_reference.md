---
type: reference
audience: operator
verified: 2026-12-26
executable: false
---

# Configuration reference: every setting and every limit

> If requests slow down or fail under load, start with [Tuning for performance](#tuning-for-performance).
> For the rest of the architecture, see [`README.md`](./README.md).

## What it is

This page is the one place that states every limit in `agentsfleet` and every key of its two configuration files.
A limit is a number that can refuse, cut, end, expire or drop something a person, a fleet or an app does.
If a number does one of those and is not here, treat that as a defect.

The daemon, `agentsfleetd`, and the runner, `agentsfleet-runner`, each read one TOML file.
You can omit any key, and both programs then use the default this page states.

| Name on this page | File named by | Parser |
|---|---|---|
| daemon file | `--config FILE` or `AGENTSFLEET_CONFIG_FILE` | `rustd/crates/daemon/main/src/config/` (`settings/mod.rs`, `tuning/mod.rs`, `mod.rs`) |
| runner file | `AGENTSFLEET_RUNNER_CONFIG_FILE` | `rustd/crates/runner/main/src/config/` (`mod.rs`, `tuning/mod.rs`) |

For examples with comments, see the Fly files in `deploy/fly/` and `deploy/baremetal/agentsfleet-runner.toml`.
This daemon file raises the limit from 256 to 512 simultaneous requests and reduces the default database pool from 20 connections to 10.

```toml
[server]
max_in_flight_requests = 512

[database]
max_connections = 10
```

## Why it exists

A limit stays in the code when a provider, a transport, the operating system or Postgres forces it.
It also stays when Indy, the owner, named its number.
A row whose cause reads "nothing" is an exception to question, and it says why it is still here.

[The limits plan](../v2/reviews/limits-plan.md) records what was removed on Dec 25, 2026, and why.

A check keeps this page true.
In the code, the comment above a limit names its row, as `// limit: DT01`.
`bun scripts/checks/limits.ts`, which `make lint-source` runs, writes the last column of these tables from those comments.

It fails when a limit has no row, when a row has no limit, or when a row says another number than the code holds.
Run it with `--write` after you change a number, then correct the row's own words.

Both programs use tested defaults when you omit the file, so change only what your deployment needs.
They reject invalid values at startup, so a typo cannot silently change a limit.

## How to read it

| Mark | Meaning |
|---|---|
| ⚙️ | You can set it. The cell names the file, the key and the values it accepts. |
| 🔒 | It is fixed in the code. Changing it needs a new build. |
| 🌐 | A provider or a host outside `agentsfleet` imposes it. |

- **Row** names one limit. The check cannot read a row that starts with `EX` or `DP`. An outside company, the model library or a deployment file sets that limit.
- **Value** is the default in code. Where a deployment sets another number, the cell says so.
- **Set with** says "1 up" when a key accepts any whole number from 1.
- **What forces it** names the outside cause, or Indy and the date of the decision. The word "nothing" opens every row that no cause forces, followed by why the limit is kept.
- **When you meet it** says what happens and what you read.
- **Source** gives each constant that decides the limit, its value and its file. The check writes it; edit the code instead. Each crate sits at `rustd/crates/<layer>/<crate>/`; `guffbolt` and `guffbolt-ai` sit in `rustd/`.

MCP is the Model Context Protocol, through which a server outside `agentsfleet` lends a fleet its tools.
NATS is the message bus that wakes daemons and carries live activity.

Sizes use kibibytes (KiB, 1,024 bytes), mebibytes (MiB, 1,024 KiB) and gibibytes (GiB, 1,024 MiB).
Milliseconds are ms and seconds are s.

| Area | Read it when |
|---|---|
| [Chat and models](#chat-and-models) | A reply fails, retries, or a message is refused |
| [Context and summaries](#context-and-summaries) | A fleet forgets what was said earlier |
| [Tools, web and MCP servers](#tools-web-and-mcp-servers) | A command, a file read, a web page or an outside tool is cut or times out |
| [Memory](#memory) | A fact is not saved or not found |
| [Durable tasks and the goal check](#durable-tasks-and-the-goal-check) | A task stops, waits or cannot publish |
| [Subagents](#subagents) | A subagent is refused or its changes are missing |
| [Schedules and timers](#schedules-and-timers) | A timer fires late |
| [Files, uploads and saves](#files-uploads-and-saves) | A file is refused, or a saved workspace is gone |
| [Sandboxes and runners](#sandboxes-and-runners) | A run is slow, waits for a host, or loses its runner |
| [Daemon, requests and live streams](#daemon-requests-and-live-streams) | A request answers `413`, `429` or `503` |
| [Database and bus](#database-and-bus) | Requests wait for Postgres or for the message bus |
| [Sign-in and secrets](#sign-in-and-secrets) | A sign-in link, a token or a key expires |
| [Apps and webhooks](#apps-and-webhooks) | An answer or an event does not arrive |
| [Billing](#billing) | A run is refused for credit |
| [Telemetry](#telemetry) | A trace, a log or a metric is missing |
| [App](#app) | A page or a live reply stops updating |
| [Command line](#command-line) | A command waits or gives up |
| [Deployment](#deployment) | A deploy, a machine or an outside host ends work |

## Tuning for performance

Match the symptom to a row, then check the cost before changing the setting.
For example, raising the request limit can help with `429` errors only if the host and database can handle more work.

| You see | Row | Key | Move | Cost |
|---|---|---|---|---|
| Callers get `429` with `UZ-API-001` and `Retry-After: 1`, while the processor and the pool have room | DM01 | `[server] max_in_flight_requests` | Raise | More requests compete for the processor and database connections at once |
| Requests get slower as load rises, but few are refused | DM01 | `[server] max_in_flight_requests` | Lower | More callers get `429` and retry |
| Dashboards get `503` with `UZ-API-002` when opening live streams | DM02 | `[server] max_sse_streams` | Raise | Each open stream holds memory for minutes |
| Requests wait for a database connection; Postgres has free slots | DB01 | `[database] max_connections`, or `[database.api] max_connections` | Raise | Uses Postgres slots; keep the sum across replicas under Postgres `max_connections` |
| The first requests after a quiet spell are slow | DB02 | `[database] min_connections` | Raise | Idle connections sit open on Postgres |
| Short load spikes fail with `UZ-INTERNAL-001` | DB03 | `[database] acquire_timeout_seconds` | Raise | Callers wait longer before they see a failure |
| Turns wait while runners sit idle | RN24 | `[runner.scheduling] turns_per_assignment_pass` | Raise | Each assignment pass reads more rows |
| After a NATS wake link restart or a garbled wake-up, waiting work reaches runners slowly | RN25 | `[runner.scheduling] max_concurrent_recovery_assignments` | Raise | That catch-up puts more load on the database at once |
| `agentsfleet_fleet_ready_wake_queue_events_total` shows `evicted` wake-ups | DB09 | `[nats] wake_queue_capacity_fleets` | Raise | More memory per daemon; evicted work is not lost, it stays in Postgres |
| New messages are refused during a burst that runners can absorb | CH11 | `[fleet.turns] max_queued_turns` | Raise | A larger backlog waits longer for a runner |
| Clients page through long lists one small page at a time | DM05 | `[server] default_page_size` | Raise | Each list read returns more rows |
| One large list read slows the API or the database | DM05 | `[server] max_page_size` | Lower | Clients need more requests for a full list |
| Runner metrics show the runner label `_other` | TE01 | `[telemetry] max_metric_series` | Raise | The metrics backend stores more series |
| Runs fail because they need more memory | RN01 | Runner `[sandbox] memory_mib` | Raise | Fewer runs fit on one host |
| Runs fail with a full disk | RN02 | Runner `[sandbox] disk_mib` | Raise | Fewer runs fit on the host's disk |
| Builds and installs inside runs are slow on disk | RN05 | Runner `[sandbox] io_mib_per_second` | Raise | One busy run can slow the other runs on the host |
| Long model replies fail mid-stream after a silence | CH07 | Runner `[inference] stream_idle_timeout_seconds` | Raise | A stuck provider holds the run longer |
| Goal checks time out on a slow model | DT01 | Runner `[provider] decision_call_timeout_seconds` | Raise | A stuck call holds the run longer |

The daemon sends each runner its worker count when they connect (`afr_supervisor/src/worker_pool/mod.rs`).
The runner has no file setting for this count; see RN09.

## Chat and models

<a id="inference-provider-provider_retries"></a>

| Row | Limit | Value | Set with | What forces it | When you meet it | Source |
|---|---|---|---|---|---|---|
| CH01 | Length of one message, and of every other text a person or a fleet writes: a secret's value, an approval note, an answer, a schedule's message, a subagent's instructions | 1,048,576 characters; for a secret's stored value, bytes | 🔒 | Indy, Nov 20, 2026 | Refused; the sentence names the field and the number | `MAX_DATA_BYTES` = `af_validate::TEXT_MAX_CHARS` in `afd_vault/src/secret.rs`<br>`TEXT_MAX_CHARS` = `1 << 20` in `af_validate/src/text.rs` |
| CH02 | Times one model request is sent | 5 | ⚙️ runner file, `[provider_retries] max_attempts`, 1 up | Indy, Dec 25, 2026 | A short provider error passes unseen; after the fifth the turn fails with the provider's error | `max_attempts` = `5` in `af_providers/src/retry/settings.rs`<br>`ATTEMPTS` = `5` in `guffbolt-ai/src/wire/retry/mod.rs` |
| CH03 | Times one reply stream is opened | 6 | ⚙️ runner file, `[provider_retries] max_stream_open_attempts`, 1 up | Indy, Dec 25, 2026 | The stream is opened again only while the reply has shown nothing and cost nothing; after the sixth the turn fails | `max_stream_open_attempts` = `6` in `af_providers/src/retry/settings.rs`<br>`OPENINGS` = `6` in `guffbolt-ai/src/wire/retry/mod.rs` |
| CH04 | First wait before a request is sent again | 1,000 ms, doubling each time | ⚙️ runner file, `[provider_retries] initial_backoff_ms`, 1 up (at most `max_retry_after_seconds * 1,000`) | nothing; it paces the retries of CH02 | The chat waits longer or shorter between tries; boot rejects an initial wait above CH05 | `initial_backoff_ms` = `1000` in `af_providers/src/retry/settings.rs`<br>`BACKOFF` = `Duration::from_secs(1)` in `guffbolt-ai/src/wire/retry/mod.rs` |
| CH05 | Longest wait a provider may ask for | 60 s | ⚙️ runner file, `[provider_retries] max_retry_after_seconds`, 1 up | the provider: a limit per minute resets within 60 s | A provider that asks for longer is out of quota, so the turn fails at once | `max_retry_after_seconds` = `60` in `af_providers/src/retry/settings.rs`<br>`WAIT_CEILING` = `Duration::from_secs(60)` in `guffbolt-ai/src/wire/retry/mod.rs` |
| CH06 | Time to connect to a provider | 10 s; 30 s when `guffbolt-ai` is used on its own | ⚙️ runner file, `[inference] connect_timeout_seconds`, 1 up | transport: a dead address would wait out the kernel's own tries | Sent again under CH02; raise it on a slow network | `CONNECT_TIMEOUT` = `Duration::from_secs(10)` in `af_providers/src/settings/timeouts.rs`<br>`CONNECT_TIMEOUT` = `Duration::from_secs(30)` in `guffbolt-ai/src/wire/transport/reqwest.rs` |
| CH07 | Silence before or during a reply | 300 s | ⚙️ runner file, `[inference] stream_idle_timeout_seconds`, 1 up | transport: a connection that never closes would hold the run for good | The stream is dropped and the turn fails. CH03 opens a stream again only when it broke off, not when it fell silent | `READ_TIMEOUT` = `Duration::from_secs(300)` in `guffbolt-ai/src/wire/stream/mod.rs` |
| CH08 | Size of one model reply, and of a provider's refusal | 32 MiB; 1 MiB | 🔒 | transport: the reply travels in one runner message (RN16) | A larger reply fails the turn; a refusal is read no further | `MAX_ERROR_BODY_BYTES` = `1024 * 1024` in `main/src/plane/github/http.rs`<br>`REFUSAL_MAX_BYTES` = `1 << 20` in `guffbolt-ai/src/wire/retry/mod.rs` |
| CH09 | Picture the model is shown | 2,048 pixels on the longest side and 5 MiB after scaling; at most 16,384 pixels a side and 128 MiB of pixels to open one | ⚙️ runner file, `[tools] max_image_dimension_px` and `max_image_mib`, 1 up, for pictures a tool reads; 🔒 for a picture attached to a message | the provider, and Indy, Nov 21, 2026, for the 5 MiB; memory for the opening | A picture is scaled down. Past 5 MiB, a tool's call fails and says so; for an attached picture the model gets the file's path, and only the runner's log says why | `MAX_DECODE_ALLOC_BYTES` = `128 * 1024 * 1024`, `MAX_DECODE_DIMENSION` = `16_384` in `guffbolt/src/tools/files/image_codec.rs`<br>`max_image_dimension` = `2048`, `max_image_bytes` = `5 * 1024 * 1024` in `guffbolt/src/tools/limits.rs` |
| CH10 | Runs one turn may use | 3 | ⚙️ daemon file, `[fleet.turns] max_runs_per_turn`, 1 up | Indy, Nov 21, 2026 | A turn whose runner crashes moves to another runner; after the third it fails | `DEFAULT_MAX_RUNS_PER_TURN` = `3` in `af_core/src/limits.rs` |
| CH11 | Turns waiting across the whole deployment | 100,000, counted again every 1,000 turns or 5 s, and every 500 ms while refusing | ⚙️ daemon file, `[fleet.turns] max_queued_turns`, 1 up | Postgres: each count reads every waiting row | New messages are refused until the backlog falls; no fleet has a limit of its own | `DEPLOYMENT_BACKLOG_BUDGET` = `100_000` in `afd_turns/src/budget/mod.rs` |
| CH12 | Messages in one page of a chat | 25 when none is asked; 100 at most | ⚙️ daemon file, `[server] default_thread_page_size` and `max_thread_page_size`, 1 up | Indy, Nov 21, 2026 | Older messages load as you scroll; a caller that asks for more is refused with the number | `THREAD_DEFAULT_LIMIT` = `25`, `THREAD_MAX_LIMIT` = `100` in `afd_turns/src/view/history/mod.rs` |
| EX01 | A model's window, longest prompt and longest reply | one entry per model, each with the page it was read from | 🌐 | the provider | History is summarized before the window fills (CX01); a reply stops at the model's longest | `af_observability/src/semconv/model-library-allowlist.json` |

A turn has no limit on model calls or steps.
A question waits for its answer, and an access request waits for its decision, with no deadline.

## Context and summaries

| Row | Limit | Value | Set with | What forces it | When you meet it | Source |
|---|---|---|---|---|---|---|
| CX01 | Share of the longest prompt a model takes at which older history is summarized | 90 percent | 🔒; a fleet may only lower it | the provider: it refuses a longer prompt | The chat pauses for a summary, then goes on | `COMPACT_PERCENT` = `90` in `af_context/src/window.rs` |
| CX02 | Share of the window that input may use | 95 percent | 🔒 | the provider: the rest holds the request's own framing | Older history is summarized first. If the provider still answers "too long", the chat is summarized and sent once more | `SAFE_PERCENT` = `95` in `af_context/src/window.rs` |
| CX03 | Newest messages kept word for word when the rest is summarized | 20,000 tokens, and always the last exchange | 🔒 | Indy, Dec 25, 2026 | The model reads older messages as a summary; you still see all of them | `RETAIN_RECENT_TOKENS` = `20_000` in `af_context/src/plan.rs` |
| CX05 | Chat history sent to one run | 32 MiB, read 100 turns at a time | ⚙️ daemon file, `[fleet.turns] history_turns_per_page`, 1 up, for the 100; 🔒 for the 32 MiB | transport: one runner message (RN16); Indy, Nov 21, 2026, removed every smaller cap | The oldest turns are left out and the daemon logs it. An emptied tool call reads `[cut to fit the run frame]`. A smaller page can slow loading a long chat | `HISTORY_PAGE_TURNS` = `100` in `afd_fleet/src/run/history.rs` |

## Tools, web and MCP servers

<a id="tools"></a>

| Row | Limit | Value | Set with | What forces it | When you meet it | Source |
|---|---|---|---|---|---|---|
| TL01 | A `git` command that names no time | 10 s | ⚙️ runner file, `[tools] default_shell_timeout_seconds`, 1 to 2,147,483 | nothing; it is a default the model may raise | The command is stopped and the model reads that it ran out of time. The key governs only `git` | `default_timeout` = `Duration::from_secs(10)` in `guffbolt/src/tools/limits.rs` |
| TL02 | Wait for a running command's output | 5 s when the model names none; 30 s at most | ⚙️ runner file, `[tools] max_command_output_wait_ms`, 1 up, for the 30 s; 🔒 for the 5 s | nothing; the command keeps running either way | The command moves to the background, and one that stays silent is reported after 60 s | `max_yield` = `Duration::from_secs(30)` in `guffbolt/src/tools/limits.rs`<br>`DEFAULT_WAIT_BEFORE_ASYNC` = `Duration::from_secs(5)`, `DEFAULT_NOTIFICATION_TIMEOUT` = `Duration::from_secs(60)` in `guffbolt/src/tools/process/run_command.rs` |
| TL03 | Longest time a command may ask for | 2,147,483,647 ms, about 24.8 days | 🔒 | Indy, Nov 21, 2026 | A longer time is lowered to this one | `TIMEOUT_MAX` = `Duration::from_millis(2_147_483_647)` in `guffbolt/src/tools/process/oneshot.rs` |
| TL04 | Background processes one run keeps open | 64; the 8 newest are never closed to make room | ⚙️ runner file, `[tools] max_shell_processes_per_run`, 9 up | the operating system: each holds memory in the sandbox | The oldest process is closed to make room for a new one | `SESSIONS_PER_RUN_MAX` = `64` in `guffbolt/src/tools/process/sessions/mod.rs` |
| TL05 | Records of ended processes, and process notices not yet read | 256; 1,024 | 🔒 | the operating system: memory in a run that may last days | The oldest record or notice is forgotten | `FINISHED_HISTORY_MAX` = `256` in `afg_agent/src/server/session_process.rs`<br>`FINISHED_HISTORY_MAX` = `256`, `MAX_QUEUED_EVENTS` = `1024` in `guffbolt/src/tools/process/sessions/book.rs` |
| TL06 | Output the model reads back from a command, a process check, a process notice or a browser page | 10,000 tokens, counted as 40,000 bytes; for a command the model may ask for more, up to TL07 | 🔒 | Indy, Nov 21, 2026 | The middle is cut and the cut is marked; the saved record keeps the whole output | `SNAPSHOT_MAX_BYTES` = `40_000` in `afr_supervisor/src/browser/snapshot.rs`<br>`DEFAULT_BYTES` = `OUTPUT_TOKENS_DEFAULT * BYTES_PER_TOKEN` in `guffbolt/src/tools/process/output.rs` |
| TL07 | Unread output kept from one running command | 512 KiB from its start and 512 KiB from its end | ⚙️ runner file, `[tools] output_edge_kib`, 1 up | the operating system: every running command holds this memory | The middle is dropped, and the text says how much | `EDGE_BYTES` = `512 * 1024` in `af_guest_wire/src/output.rs`<br>`EDGE_BYTES` = `512 * 1024` in `guffbolt/src/tools/env/mod.rs` |
| TL08 | Time to stop a command | 2 s to end, 2 s for its last output, 1 s to answer; 5 s for everything a stopped run still has open | 🔒 | Indy, Nov 24, 2026, for the 5 s; the others must fit inside it | The command is killed, and output after that is lost | `DRAIN_BYTES_MAX` = `2 * OUTPUT_BACKLOG * READ_CHUNK_BYTES` in `afg_agent/src/server/process/mod.rs`<br>`KILL_GRACE` = `Duration::from_secs(2)`, `DRAIN_GRACE` = `Duration::from_secs(2)` in `af_guest_wire/src/timing.rs`<br>`ENGINE_STOP_GRACE` = `std::time::Duration::from_secs(5)` in `afr_tools/src/lib.rs`<br>`DRAIN_GRACE` = `Duration::from_secs(2)` in `guffbolt/src/tools/env/local/process.rs`<br>`ENDING_GRACE_DEFAULT` = `Duration::from_secs(5)` in `guffbolt/src/tools/env/mod.rs` |
| TL09 | One call into a sandbox | 30 s; 8 calls into one sandbox at once | 🔒 | transport: a frozen sandbox never answers; memory and cores in the sandbox for the 8 | The tool call fails and the model reads why; a ninth parallel call waits for a slot | `CALL_DEADLINE` = `Duration::from_secs(30)` in `af_guest_wire/src/timing.rs`<br>`CALLS_AT_ONCE` = `8` in `afr_guest_client/src/client/mod.rs` |
| TL10 | One file read | 8 MiB, and 2,000 lines when the model names none | ⚙️ runner file, `[tools] max_file_read_mib` and `default_file_read_lines`, 1 up | Indy, Nov 21, 2026, for the 8 MiB; nothing for the 2,000, a default the model may raise | The read stops with a line that says how to read on | `MAX_READ_BYTES` = `8 * 1024 * 1024` in `af_guest_wire/src/protocol/mod.rs`<br>`MAX_READ_BYTES` = `8 * 1024 * 1024` in `guffbolt/src/tools/env/mod.rs`<br>`default_read_lines` = `2000` in `guffbolt/src/tools/limits.rs` |
| TL11 | One message between the runner and a sandbox | 64 MiB, the same at both ends | ⚙️ runner file, `[guest] max_frame_mib`, 7 up | Indy, Nov 21, 2026 | A larger file write is refused. Lower it to limit how much a hostile sandbox can make the runner hold | `MAX_FRAME_BYTES` = `64 * 1024 * 1024` in `af_guest_wire/src/protocol/mod.rs` |
| TL12 | Results one listing or search returns | 4,096 names in a listing. When the model names no number: `ls` 500, `find` 1,000, `grep` 100 lines of 500 characters, a tool search 8 tools, a memory lookup 5 entries | 🔒 | transport for the 4,096: the listing must fit TL11; nothing for the rest, defaults the model may raise | The answer says that more exist, and a cut line says so | `MAX_LIST_ENTRIES` = `4_096` in `af_guest_wire/src/files.rs` |
| TL13 | Output and input waiting between a process and the runner | 64 pieces of output, about 1 MiB; 16 writes | 🔒 | the operating system: memory | The process waits to write more output; a seventeenth write to it is refused | `OUTPUT_BACKLOG` = `64` in `afg_agent/src/server/launch/mod.rs`<br>`OUTPUT_LINES_IN_FLIGHT` = `64` in `afg_agent/src/server/mod.rs`<br>`INPUT_BACKLOG` = `16` in `afg_agent/src/server/process/mod.rs` |
| TL14 | Body of a web page or an HTTP reply | 5 MiB read; the model is shown the part TL06 allows | 🔒 | Indy, Dec 25, 2026 | The model reads the first part and how much is left out | `RESPONSE_MAX_BYTES` = `5 * 1024 * 1024` in `af_egress/src/network/limits.rs`<br>`RESPONSE_MAX_BYTES` = `5 * 1024 * 1024` in `guffbolt/src/tools/outbound/mod.rs` |
| TL15 | Time for one web fetch or HTTP call | 30 s in all, 10 s of it to connect | ⚙️ runner file, `[egress] request_timeout_seconds`, 1 up, and `connect_timeout_seconds`, 1 to the whole time | nothing; a site that never answers would hold the run | The call fails and the model reads that it ran out of time | `REQUEST_TIMEOUT` = `Duration::from_secs(30)`, `CONNECT_TIMEOUT` = `Duration::from_secs(10)` in `af_egress/src/network/limits.rs`<br>`REQUEST_TIMEOUT` = `Duration::from_secs(30)` in `guffbolt/src/tools/outbound/local.rs` |
| TL16 | Redirects followed | 20 | ⚙️ runner file, `[egress] max_redirects`, 1 up | transport: the Fetch standard's own number | The fetch is refused | `MAX_REDIRECTS` = `20` in `af_egress/src/redirect/mod.rs`<br>`REDIRECTS_MAX` = `20` in `guffbolt/src/tools/outbound/local.rs` |
| TL17 | Memory to mask secrets in redirect addresses | 10 MiB | ⚙️ runner file, `[egress] max_secret_mask_mib`, 1 up | the operating system for the memory; redirect URL length itself has no invented cap beyond HTTP headers | The fetch is refused when secret masking exceeds 10 MiB; an invalid redirect target is reported as upstream unreachable | `MASK_MATCHER_BYTES` = `10 * 1024 * 1024` in `af_egress/src/redirect/mod.rs` |
| TL18 | Web search | 20 results; 12 s in all | 🔒 | the provider for the 20 (Parallel caps search at 20 results; extra rows truncate cleanly); transport for the 12 s: the runner waits 20 s for the daemon (RN14) | Up to 20 results return; a timeout fails the search and the model may ask again | `RESULT_COUNT` = `20` in `af_providers/src/web/mod.rs`<br>`WEB_DEADLINE` = `Duration::from_secs(12)` in `af_wire/src/web/mod.rs` |
| TL19 | One call to an MCP server's tool | 300 s | 🔒 | Indy, Nov 21, 2026 | The call fails and the model reads why | `CALL_TIMEOUT` = `Duration::from_secs(300)` in `guffbolt/src/tools/mcp/mod.rs` |
| TL20 | Time for an MCP server to start and list its tools | 30 s, in a run (connected concurrently) and when you test it; 60 s OAuth refresh lease | 🔒 | Indy, Dec 25, 2026 | In a run its tools are missing while healthy servers still connect, and only the runner's log says so. **Test connection** says why it failed | `DEFAULT_PROBE_TIMEOUT` = `Duration::from_secs(30)` in `afd_app/src/mcp/probe.rs`<br>`LEASE` = `Duration::from_secs(DEFAULT_PROBE_TIMEOUT.as_secs() * 2)` in `afd_app/src/mcp/refresh.rs`<br>`MCP_CONNECT_TIMEOUT` = `Duration::from_secs(30)` in `afr_tools/src/backed/mcp.rs` |
| TL21 | Reply an MCP server may give when you test it | 32 MiB | 🔒 | transport: one runner message (RN16) | The test fails and says so; the server stays registered | `MAX_PROBE_BODY_BYTES` = `af_wire::protocol::MESSAGE_BYTES_MAX` in `afd_app/src/mcp/probe.rs` |
| TL22 | Name of an MCP server's tool, server name included | 64 characters | 🌐 | the provider: the longest name a model's function may have | A longer name is shortened with a deterministic hash suffix so sibling tools stay distinct; only exact name collisions are left out and logged | `NAME_MAX` = `64` in `guffbolt/src/tools/mcp/mod.rs` |
| TL23 | Short name of an MCP server | 64 characters | 🔒 | aligned with DM12 short names | Refused with the number; the app shortens the name it suggests | `slug` = `length(min = 1, max = 64), custom(nul_free)` in `afd_api_wire/src/mcp.rs`<br>`MAX_SLUG_LEN` = `64` in `afd_app/src/mcp/model.rs` |
| TL24 | Longest `sleep` | 12 hours | ⚙️ runner file, `[tools] max_sleep_hours`, 1 up | Indy, Nov 21, 2026 | A longer sleep ends after 12 hours; a new message ends any sleep early | `max_sleep_hours` = `range(min = 1, max = u64::MAX / 3600)` in `main/src/config/tuning/tools.rs`<br>`max_sleep` = `Duration::from_hours(12)` in `guffbolt/src/tools/limits.rs` |
| TL25 | Browser screenshot | 8 MiB | 🔒 | Indy, Nov 21, 2026: a screenshot is a file read (TL10); it also has to fit what a tool may answer with | The browser call fails | `MAX_BYTES` = `8 * 1024 * 1024` in `af_wire/src/artifact.rs` |
| TL26 | Short record of a tool call on a chat row | arguments 2,048 bytes and each text in them 256; output 5 lines or 1,024 bytes from each end | 🔒 | Indy, Nov 21, 2026 | The row ends in an ellipsis; opening it shows the whole output | `ARGS_MAX_BYTES` = `2048`, `ARGS_LEAF_MAX_BYTES` = `256`, `OUTPUT_EDGE_MAX_LINES` = `5`, `OUTPUT_EDGE_MAX_BYTES` = `1024` in `af_wire/src/tool_trace/mod.rs` |

Read-only tool calls of one step all start at once.
An edit may touch any number of files.

## Memory

| Row | Limit | Value | Set with | What forces it | When you meet it | Source |
|---|---|---|---|---|---|---|
| ME01 | Time for one memory lookup, and inline retries | 12 s; 1 inline retry after 100 ms to 250 ms | ⚙️ daemon file, `[memory.hybrid] recall_timeout_ms`, 100 to 15,000 ms; 🔒 for the 1 retry | Indy, Dec 25, 2026; it must end inside the runner's 20 s call (RN14) | A plain text search answers in place of the search by meaning | `INLINE_RETRY_MAX_TIMES` = `1`, `INLINE_RETRY_MIN_DELAY` = `Duration::from_millis(100)`, `INLINE_RETRY_MAX_DELAY` = `Duration::from_millis(250)` in `afd_memory/src/backend/hybrid/openai_errors.rs`<br>`DEFAULT_RECALL_TIMEOUT` = `Duration::from_secs(12)` in `afd_memory/src/memories.rs`<br>`RECALL_DEADLINE_MAX` = `Duration::from_secs(15)` in `af_wire/src/memory.rs` |
| ME02 | Time for one call that draws memories from a finished turn | 120 s | ⚙️ daemon file, `[memory.hybrid] ingest_timeout_ms`, 500 up | Indy, Dec 25, 2026 | Nobody waits on it. It is tried again, with waits that double from 2 s and never stop | `FIRST_BACKOFF` = `Duration::from_secs(2)` in `afd_memory/src/ingest/worker_marks.rs`<br>`DEFAULT_INGEST_TIMEOUT` = `Duration::from_mins(2)` in `afd_memory/src/ingest/worker.rs` |
| ME04 | Pause after the memory provider refuses the key or reports no credit, and the part of its error that is read | 5 minutes; 1 MiB | 🔒 | the provider: only a person can fix it; 1 MiB matches CH08 and AU05 | New memories wait up to 5 minutes after you fix the key. A refusal body is read up to 1 MiB before classifying | `KEY_COOLDOWN` = `Duration::from_mins(5)` in `afd_memory/src/backend/failure.rs`<br>`MAX_ERROR_BODY_BYTES` = `1024 * 1024` in `afd_memory/src/backend/hybrid/openai_errors.rs` |
| ME05 | What the search for related facts reads of a finished turn, and the size of the request that draws new ones | the first 8,192 bytes; 272,000 bytes, where the whole turn comes first and related facts fill the rest | 🌐 | the provider: `text-embedding-3-small` reads 8,192 tokens and the extraction model 272,000, and a token is at least one byte | A fact related only to later text may be saved twice | `LLM_INPUT_MAX_BYTES` = `272_000` in `afd_memory/src/backend/hybrid/prompt.rs`<br>`TURN_QUERY_MAX_BYTES` = `8_192` in `afd_memory/src/backend/hybrid/reconcile.rs` |
| ME06 | Memory loaded into a new run | 256 KiB of the fleet's own entries, then 64 KiB of entries the workspace shares | 🔒 | the provider: it must fit the model's window beside the chat | The rest stays saved and a lookup finds it; the run is not told it holds a part | `LOAD_WINDOW_BYTES` = `256 * 1024`, `LOAD_SHARED_BYTES` = `LOAD_WINDOW_BYTES.div_euclid(4)` in `af_wire/src/memory.rs` |
| ME07 | Key or category of one memory | 2,668 bytes | 🔒 | Postgres: an index entry holds 2,704 bytes | Refused with the number | `INDEXED_TEXT_MAX_BYTES` = `2704 - 8 - 16 - 8 - 4` in `af_wire/src/memory.rs` |
| EX02 | Distinct words in one memory | 1 MiB, positions included | 🌐 | Postgres: the size of a full-text index entry | The save fails | the `tsvector` column of `memory.entries` |
| EX03 | Numbers in one memory's embedding | 1,536 | 🌐 | Postgres: the width of the column | An `embed_model` of another width boots, but no new memory is saved. Each turn waits and is tried again until you correct the model | `EMBEDDING_DIM`, `afd_memory/src/backend/hybrid/openai.rs` |

A run may look up memory as often as it needs.
The model that draws memories is offered every fact the fleet holds, related ones first, until the request holds 272,000 bytes (ME05).

Other settings:

| Setting in the daemon file | Default | Change it when… |
|---|---|---|
| `[memory.hybrid] openai_base_url` | `https://api.openai.com/v1` | You point memory extraction and embeddings at an OpenAI-compatible proxy |
| `[memory.hybrid] llm_model` | `gpt-5.4-nano` | You switch the model used by `memory:ingest` to draw memories; it must read at least 272,000 tokens (ME05) |
| `[memory.hybrid] embed_model` | `text-embedding-3-small` | You switch the embedding model; its width must match EX03 |

The settings under `[memory.hybrid]` govern extraction (`memory:ingest`) and lookup (`memory_recall`) over Postgres `pgvector` and full-text search.

## Durable tasks and the goal check

A task works in slices, and a separate model checks the goal at the end of each slice.

| Row | Limit | Value | Set with | What forces it | When you meet it | Source |
|---|---|---|---|---|---|---|
| DT01 | One call to the model that checks the goal | 300 s, 3 s of it to connect | ⚙️ runner file, `[provider] decision_call_timeout_seconds`, 1 up, and `decision_connect_timeout_seconds`, 1 to the whole time | Indy, Dec 25, 2026 | The task stops and reads "we could not check whether the goal is met, because the check did not answer in time" | `CONNECT_TIMEOUT` = `Duration::from_secs(3)` in `af_providers/src/decision/client.rs` |
| DT02 | Times one goal check is sent | 5 | 🔒 | Indy, Dec 25, 2026 | It is sent again on 429 or transient 5xx provider responses within the budget; after the fifth, as DT01 | `DECISION_SENDS` = `5` in `af_wire/src/durable_task/decision.rs` |
| DT03 | One goal check, every send and wait included | 300 s | 🔒 | Indy, Dec 25, 2026 | As DT01 | `DECISION_TIME` = `Duration::from_mins(5)` in `af_wire/src/durable_task/decision.rs` |
| EX16 | How sure the checking model must be, as a share of 10,000 | 9,500 for each finish line; 8,000 and 7,000 to go on; 8,500 and 7,500 to wait | ⚙️ the checking model's entry in the model library, not a file; 0 to 10,000 | nothing; two answers per message in one trial are the only evidence | If DONE is chosen with an unmet statement, the task hands back to the fleet to continue instead of blocking | `statement_min_bps`, `af_wire/src/decision/config.rs`; `deploy/local/bootstrap-decision.ts` |
| DT05 | One slice of a task | 10 minutes of work, then 5 minutes for the goal check and 2 minutes for the hand-off | ⚙️ daemon file, `[durable_tasks] slice_seconds`, 1 up, for the work; 🔒 for the 5 and the 2 | Indy, Dec 25, 2026; the payer's wallet is checked before each slice | The task goes on in the next slice and loses nothing | `SLICE` = `std::time::Duration::from_mins(10)` in `afd_fleet/src/durable_task/run.rs`<br>`DECISION_TIME` = `Duration::from_mins(5)`, `HANDOFF_TIME` = `Duration::from_mins(2)` in `af_wire/src/durable_task/decision.rs` |
| DT06 | One step against GitHub or storage | 30 s; one GitHub read 10 s, one write 90 s (DT09), and a 32 MiB reply | ⚙️ daemon file, `[durable_tasks] operation_timeout_seconds`, 1 up, for the 30 s; 🔒 for the rest | transport: a third party that never answers; the runner message (RN16) for the size | The step is tried again | `OPERATION_TIMEOUT` = `std::time::Duration::from_secs(30)` in `afd_fleet/src/durable_task/decision/mod.rs`<br>`READ_TIME` = `Duration::from_secs(10)` in `afd_fleet/src/durable_task/github/http.rs`<br>`REQUEST_TIMEOUT` = `Duration::from_secs(10)`, `MAX_RESPONSE_BYTES` = `af_wire::protocol::MESSAGE_BYTES_MAX` in `main/src/plane/github/http.rs`<br>`REFRESH_TIMEOUT` = `Duration::from_secs(30)` in `main/src/plane/github/mod.rs` |
| DT07 | Waits when GitHub does not answer or limits us | 2 s doubling to 60 s, with no last try; 300 s when GitHub limits us and names no time | 🔒 | the provider for the 300 s; nothing for the rest, which only paces | The task shows that it waits; GitHub trouble never blocks it | `COOLDOWN` = `Duration::from_secs(300)` in `afd_fleet/src/durable_task/github/http.rs`<br>`HEAD_REFRESH_RETRY_INITIAL_SECS` = `2`, `HEAD_REFRESH_RETRY_MAX_SECS` = `60` in `afd_fleet/src/durable_task/head_retry.rs` |
| DT08 | Looks at a pull request whose checks have not reported | after 60 s, then 5, 15 and every 30 minutes | 🔒 | nothing; it covers a webhook that never arrived | Also checks legacy GitHub commit statuses when check-runs are empty; keeps waiting instead of hard-blocking as `no_checks` | `WAIT_RECHECK_INITIAL_DELAY` = `Duration::from_secs(60)`, `WAIT_RECHECK_BACKOFF_SECS` = `[300, 900, 1_800]` in `afd_fleet/src/durable_task/waits/mod.rs` |
| DT09 | Time to use a permit to publish | 90 s | 🔒 | security: it is authority to push to your repository | The permit lapses, nothing is pushed, and the task may ask again | `PUBLICATION_TIME` = `Duration::from_secs(90)` in `af_wire/src/durable_task/effect.rs` |
| DT10 | Content one publication carries, and its validation command | 32 MiB of changed files; the command may use all the time its run has left | 🔒 | transport: one runner message (RN16) | Refused, and the fleet reads the reason. Failed validation shows the end of its log | `MESSAGE_BYTES_MAX` = `32 * 1024 * 1024` in `af_wire/src/protocol/mod.rs` |
| DT11 | Text of a task | title: CH01; objective and each later message: 32 MiB; 1 task action in each call | 🔒 | transport: one runner message (RN16) | Refused when a text passes CH01 or RN16, or when a call carries more than 1 task action | `items` = `length(min = 1, max = 1), dive` in `af_wire/src/durable_task/binding.rs` |
| EX04 | Evidence the checking model reads | 32,000 tokens, counted as 128,000 bytes | 🌐 | the provider: TypeSafe's documented window | The evidence is summarized to fit | `deploy/local/bootstrap-decision.ts` |

By default a task has no limit on its lifetime, active time, runs, publications or goal checks.
Only the payer's wallet stops spending (BL01; Indy, Dec 10, 2026).

A fleet may hold any number of tasks.
A publication may change any number of files, at any depth, in a repository of any size.

A task reads its messages 4 at a time and its publications 50 at a time, and the next read takes the rest.

## Subagents

| Row | Limit | Value | Set with | What forces it | When you meet it | Source |
|---|---|---|---|---|---|---|
| SA01 | Subagents one chat keeps open, all levels together | 8 | ⚙️ runner file, `[tools] max_open_subagents`, 1 up, for subagents that end with the turn; 🔒 for those that outlive it | Indy, Dec 8, 2026 | The ninth is refused | `MAX_OPEN_SUBAGENTS` = `8` in `afd_fleet/src/subagent/mod.rs` |
| SA02 | How deep subagents may start their own | 2 levels | ⚙️ runner file, `[tools] max_subagent_depth`, 1 to 2 | nothing; it keeps one request from filling a runner host | Refused with the number | `MAX_SUBAGENT_DEPTH` = `2` in `afd_fleet/src/subagent/mod.rs` |
| SA03 | Wait for a subagent | 30 s when the parent names none; 3,600 s at most | ⚙️ runner file, `[tools] max_subagent_wait_seconds`, 1 up, for the 3,600; 🔒 for the 30 | nothing; the subagent keeps working after the wait | The parent goes on without the answer and may wait again | `WAIT_DEFAULT` = `Duration::from_secs(30)` in `guffbolt/src/tools/agents/mod.rs`<br>`max_wait` = `Duration::from_hours(1)` in `guffbolt/src/tools/limits.rs` |
| SA04 | Changes a subagent hands back to its parent | 256 KiB of patch; 32 waiting for one parent; 30 s for each `git` step | 🔒 | nothing; the patch rides inside a report, and larger changes need another way to travel | The changes are left out, and only the runner's log says so | `MAX_SHARE_OVERLAYS` = `32` in `afd_fleet/src/subagent/mod.rs`<br>`SHARE_OVERLAY_MAX_BYTES` = `256 * 1024`, `GIT_OP_TIMEOUT` = `Duration::from_secs(30)` in `afr_supervisor/src/run_loop/subagent_workspace.rs` |

A subagent's instructions, role, model and messages follow CH01, and its registered type name follows DB10.
The list of subagents is paged like every other list (DM05).

## Schedules and timers

| Row | Limit | Value | Set with | What forces it | When you meet it | Source |
|---|---|---|---|---|---|---|
| SC01 | Spread added to the firing time of a recurring schedule | up to 60 s, and at most a quarter of its interval | 🔒 | Postgres: every fleet's top-of-the-hour schedule would fire in one instant | A recurring schedule fires up to a minute late; a one-time timer does not | `MAX_JITTER` = `Duration::from_secs(60)` in `afd_cron/src/timer/jitter.rs` |
| SC02 | Timers one daemon starts in a pass, and how long it may hold them | 64; 30 s | 🔒 | Postgres: one transaction's batch | The rest start in the next pass. When a daemon stops midway, another one starts its timers up to 30 s late | `CLAIM_BATCH_LIMIT` = `64`, `DISPATCH_CLAIM_HOLD_SECS` = `30.0` in `afd_cron/src/timer/claim.rs` |

A schedule's message and a timer's prompt follow CH01.
A timer may be set for any time Postgres can store, and a fleet may hold any number of schedules (Indy, Dec 22, 2026).

## Files, uploads and saves

A save is the copy of a sandbox's files that a later run starts from.

| Row | Limit | Value | Set with | What forces it | When you meet it | Source |
|---|---|---|---|---|---|---|
| FS01 | One file attached to a message, and all files of that message together | 20 MiB; 32 MiB | 🔒 | Indy, Dec 17, 2026; transport for the 32 MiB: the message travels as one request (DM03) | Refused: "Uploaded file exceeds the 20 MiB limit" | `MAX_UPLOAD_BYTES` = `20 * 1024 * 1024` in `afd_fleet/src/upload/mod.rs`<br>`MAX_UPLOAD_BYTES` = `20 * 1024 * 1024` in `af_guest_wire/src/uploads.rs` |
| FS02 | Name of an attached file inside the sandbox | 255 bytes | 🔒 | the operating system: Linux's longest file name | The name is shortened in the sandbox; the chat shows it whole | `MAX_SANDBOX_NAME_BYTES` = `255` in `af_guest_wire/src/uploads.rs` |
| FS03 | Headers around each attached file | 64 KiB | 🔒 | nothing; it bounds what a parser reads and never counts the file | The request is refused | `PART_FRAMING_BYTES_MAX` = `64 * 1024` in `afd_http/src/handler/multipart.rs` |
| FS04 | One file a fleet delivers | 10,000 parts of just under 32 MiB, about 312 GiB | 🌐 | the provider: the object store's part count; one runner message (RN16) for the part | The file is not delivered | `MAX_PARTS` = `10_000`, `MAX_FILE_BYTES` = `MAX_PARTS * (crate::protocol::MESSAGE_BYTES_MAX as u64 - 256)` in `af_wire/src/artifact.rs` |
| FS05 | Link to a delivered file | 2,668 bytes, and 255 for each folder or file name | 🔒 | Postgres: an index entry holds 2,704 bytes; Linux for the 255 | The file is skipped and the turn says so | `NAME_MAX_BYTES` = `255` in `af_wire/src/artifact.rs`<br>`INDEXED_TEXT_MAX_BYTES` = `2704 - 8 - 16 - 8 - 4` in `af_wire/src/memory.rs`<br>`MAX_BRANCH_SEGMENT_BYTES` = `255` in `app: lib/git-branch.ts` |
| FS06 | New bytes in one save | 16 GiB for a turn, 16 GiB for a task's base, 1 GiB for each later save of a task | ⚙️ daemon file, `[checkpoint] turn_save_ceiling_bytes`, `task_base_save_ceiling_bytes` and `task_increment_save_ceiling_bytes`, 1 up | Indy, Nov 28, 2026 | Every save past it is refused. The daemon tells the fleet's owner once when saves start to fail and once when one fits again. Encryption tags count too | `TURN_SAVE_CEILING_BYTES` = `16 * GIB`, `TASK_BASE_SAVE_CEILING_BYTES` = `16 * GIB` in `afd_fleet/src/run/save_ceilings.rs` |
| FS07 | Pieces a save travels in | 8 MiB a piece; small files packed 4 MiB at a time; a file list page of 1 MiB for a task and 512 KiB for a turn; 256 pieces in one request | 🔒 | Indy, Nov 21 and Dec 9, 2026 | Never by itself; a larger file or list takes more pieces | `CHECKPOINT_OBJECT_BYTES` = `8 * 1024 * 1024`, `CHECKPOINT_PAGE_BYTES` = `1024 * 1024`, `CHECKPOINT_BATCH` = `256` in `af_wire/src/durable_task/checkpoint/mod.rs`<br>`TURN_CHECKPOINT_PAGE_BYTES` = `512 * 1024` in `af_wire/src/run/turn_checkpoint/mod.rs` |
| FS08 | A path in a save or a publication, and links followed inside a save | 4,096 bytes; 40 links | 🔒 | the operating system: Linux's own numbers | The save or publication is refused | `MAX_LINKS` = `40` in `afd_fleet/src/durable_task/checkpoint/effective.rs`<br>`MAX_LINKS` = `40` in `af_validate/src/checkpoint_links.rs`<br>`PATH_MAX_BYTES` = `4096` in `af_wire/src/durable_task/mod.rs`<br>`value` = `length(bytes, min = 1, max = 4096), custom(path_characters)` in `afr_supervisor/src/recovery/files.rs`<br>`MAX_BRANCH_PATH_BYTES` = `4096` in `app: lib/git-branch.ts` |
| FS09 | Build cache kept with a task's save | 536,870,912 bytes (512 MiB), 200,000 files, and directory names up to 255 bytes | ⚙️ both files, `[durable_tasks.checkpoints.build_cache] max_bytes`, 1 up, and `max_entries`, 1 to 2,147,483,647 | nothing for size and count (storage cost, and the next build fills the cache again); Linux for the 255-byte directory name | The runner trims the cache in a fixed order. Set both files alike: a runner allowed more than the daemon has its saves refused | `DEFAULT_BUILD_CACHE_MAX_BYTES` = `512 * 1024 * 1024`, `DEFAULT_BUILD_CACHE_MAX_ENTRIES` = `200_000`, `directories` = `inner(length(bytes, min = 1, max = 255), custom(cache_directory_name))` in `af_wire/src/durable_task/checkpoint/build_cache.rs` |
| FS10 | How long finished turn/task R2 checkpoints and undelivered artifact staging are kept | 7 days after a turn settles; 7 days after a task ends; the newest 3 saves of a running task and 2 of a running turn | ⚙️ daemon file, `[fleet.turns.checkpoints] retention_days`, `[durable_tasks] terminal_retention_days` and `[durable_tasks.checkpoints] keep_generations`, 1 up; 🔒 for the 2 | nothing; it is storage cost, and Indy kept 7 days | Finished checkpoints and undelivered staging objects are deleted; chat history, answers, and delivered files stay | `LIVE_GENERATIONS` = `3`, `TERMINAL` = `af_core::timing::DAY.saturating_mul(7)` in `afd_fleet/src/durable_task/checkpoint/mod.rs`<br>`READY_GENERATIONS` = `2` in `afd_fleet/src/run/turn_checkpoint/mod.rs`<br>`TURN_RETENTION` = `DAY.saturating_mul(7)` in `af_core/src/timing/mod.rs` |
| FS11 | Time for all uploads or downloads of one save | 15 minutes | ⚙️ daemon file, `[fleet.turns.checkpoints] transfer_window_minutes` and `[durable_tasks.checkpoints] transfer_window_minutes`, 1 up | nothing; an abandoned transfer must end | The save or the restore fails, and the run goes on from an earlier save | `TRANSFER` = `Duration::from_mins(15)` in `afd_fleet/src/durable_task/checkpoint/mod.rs`<br>`TRANSFER` = `std::time::Duration::from_mins(15)` in `afd_fleet/src/run/turn_checkpoint/mod.rs` |
| FS12 | Life of a signed storage link | 5 minutes to start a piece; for an attached file, 1 hour more than FS11 allows, which is 75 minutes | ⚙️ daemon file, `[durable_tasks.checkpoints] upload_link_ttl_minutes` and `download_link_ttl_minutes`, 1 up; 🔒 for a chat turn and for the 1 hour | security: a signed link must expire | The runner asks for a new link. An attached file asked for later reads "download failed" | `LINK` = `Duration::from_mins(5)` in `afd_fleet/src/durable_task/checkpoint/mod.rs`<br>`FETCH_WINDOW` = `Duration::from_hours(1)` in `afd_fleet/src/run/deliver/uploads.rs` |
| FS13 | Hold on a save while it is restored, and life of an upload that never finished | hold: 2 minutes for a turn, 30 minutes for a task; unfinished uploads: 60 minutes | ⚙️ daemon file, `[fleet.turns.checkpoints] restore_pin_minutes` and `orphan_after_minutes`, `[durable_tasks.checkpoints] restore_pin_minutes` and `orphan_after_minutes`, 1 up | nothing; the hold must outlast a restore | The runner renews the hold when 90 s are left and accepts forward hold extensions. If it lapses, cleanup may delete the save during the restore | `PIN` = `Duration::from_mins(30)`, `ORPHAN` = `Duration::from_hours(1)` in `afd_fleet/src/durable_task/checkpoint/mod.rs`<br>`PIN` = `std::time::Duration::from_mins(2)`, `ORPHAN` = `std::time::Duration::from_hours(1)` in `afd_fleet/src/run/turn_checkpoint/mod.rs` |
| FS14 | Saves and restores one runner works on at once | 2, each with 4 uploads and 8 downloads | ⚙️ runner file, `[supervisor] max_concurrent_file_operations`, 1 up; 🔒 for the 4 and the 8 | the operating system: the host's disk; Indy, Nov 29, 2026, for the 8 | An optional save is skipped when both are busy, and the save before it stands | `max_concurrent_file_operations` = `range(min = 1, max = tokio::sync::Semaphore::MAX_PERMITS)`, `max_concurrent_file_operations` = `2` in `afr_supervisor/src/config/runtime.rs` |
| FS15 | One storage request | from a runner 60 s, 5 s to connect; from the daemon 300 s to connect and 300 s idle read timeout, sent once | 🔒 | transport: a peer that stops answering would hold the save for good | Active transfers past 300 s continue; a stalled transfer fails and the next one tries again | `TIMEOUT` = `Duration::from_secs(300)` in `main/src/serve/guarded.rs`<br>`REQUEST_TIMEOUT` = `Duration::from_secs(60)`, `CONNECT_TIMEOUT` = `Duration::from_secs(5)` in `afr_supervisor/src/recovery/transfer.rs` |
| FS16 | Objects deleted in one storage call | 256 | ⚙️ daemon file, `[durable_tasks.checkpoints] objects_per_delete_call`, 1 up | the provider: one call may name 1,000 | The rest go in the next pass; nobody waits | `GC_BATCH` = `256` in `afd_fleet/src/durable_task/checkpoint/mod.rs` |
| FS17 | Reading a repository | a download slower than 1,024 bytes a second for 30 s is ended; the list of tracked files gets 10 s and 32 MiB | 🔒 | transport: a stalled download never ends | The checkout fails. When the list is late, a slower way answers and nothing is lost | `LS_FILES_TIMEOUT` = `Duration::from_secs(10)`, `LS_FILES_MAX_BYTES` = `32 * 1024 * 1024` in `afr_supervisor/src/recovery/tracked.rs` |

A saved workspace may hold any number of files, and a task's saved conversation has no size limit.
A chat has no limit on the number of files attached to it, and attached files do not expire.

Git-tracked files always stay `required`, even inside a folder that counts as build cache.
If a resumed build recompiles its dependencies, check the build cache settings on the runner that made the save.

Other settings:

| Setting | File | Default | Change it when… |
|---|---|---|---|
| `[checkpoint] cipher` | daemon | `AGENTSFLEET_CHECKPOINT_CIPHER`, then `aes_256_gcm` | To measure save and restore times without encryption, choose `plain`. This stores unencrypted bytes and logs `checkpoint_cipher_plain` at startup |
| `[checkpoint.storage] endpoint` | daemon | none | You turn on task saves. Use an `https://` origin with a hostname, such as your `r2.cloudflarestorage.com` account address |
| `[checkpoint.storage] bucket` | daemon | none | You turn on task saves. The name has 3 to 63 characters |
| `[checkpoint.storage] credential_name` | daemon | none | Vault `platform_key` row in the system workspace holding the bucket's access key pair; it must follow `storage-<slug>`, for example `storage-r2`, in at most 255 bytes |
| `[durable_tasks.checkpoints.build_cache] enabled` | both | `true` | You want to turn separate storage and trimming of optional build caches on or off |
| `[durable_tasks.checkpoints.build_cache] directories` | runner | `["target", "node_modules", ".venv", ".next", "dist", ".turbo"]` | You want to change which untracked directories count as build cache. The daemon reads this key and ignores it |
| `[runner.recovery] resume_from_checkpoint` | daemon | `AGENTSFLEET_RESUME_FROM_CHECKPOINT`, then `false`; both deployments set `true` | You want a lost run to resume from its save instead of its first message |

`cipher` selects how the daemon encrypts new saves with the workspace key.
Each save records its cipher, so you can restore it after changing the setting.

To save task checkpoints, configure `[checkpoint.storage]` with an S3-compatible bucket such as Cloudflare R2.
Without this section, the daemon saves no task checkpoints.
Keep IP addresses, credentials, paths, queries and fragments out of the endpoint.

Before the first save, the daemon checks that the bucket rejects a second create request for the same object name.
It also checks that the bucket rejects content that fails the signed SHA-256 checksum.
If either check fails, the daemon keeps the bucket unavailable ([verify_bucket](../../rustd/crates/daemon/afd_fleet/src/durable_task/storage/transfer.rs)).

## Sandboxes and runners

A runner host starts one sandbox, a small virtual machine, for each run.

<a id="sandbox"></a>

| Row | Limit | Value | Set with | What forces it | When you meet it | Source |
|---|---|---|---|---|---|---|
| RN01 | Memory of one sandbox | 2,048 MiB, a quarter of it for shared memory | ⚙️ runner file, `[sandbox] memory_mib`, 1 up | the operating system: the host's memory, shared under RN07 | Commands are killed for memory. More memory means fewer runs on a host | `DEFAULT_MEMORY_BYTES` = `2 * 1024 * 1024 * 1024` in `afr_engine/src/engine/mod.rs` |
| RN02 | Disk of one sandbox | 4,096 MiB | ⚙️ runner file, `[sandbox] disk_mib`, 1 up | the operating system: the host's disk, shared under RN07 | Commands read "no space left on device". A large repository with its build output can fill it | `DEFAULT_DISK_BYTES` = `4 * 1024 * 1024 * 1024` in `afr_engine/src/engine/mod.rs` |
| RN03 | Processor share of one sandbox | 2,000 millicores, which is 2 cores | ⚙️ runner file, `[sandbox] cpu_millicores`, 1 to 32,000 | Indy, Nov 27, 2026; Firecracker allows 32 virtual processors | Heavy work is slowed, never ended | `MAX_VCPUS` = `32` in `afr_engine_firecracker/src/capabilities.rs`<br>`DEFAULT_CPU_MILLIS` = `2_000` in `afr_engine/src/engine/mod.rs` |
| RN04 | Processes and threads in one sandbox | 512 | ⚙️ runner file, `[sandbox] pids_max`, 1 to 4,194,304 | Indy, Nov 27, 2026; the kernel's own most is 4,194,304 (`PID_MAX_LIMIT`) | A new process is refused, and the runner logs `sandbox_pids_limit_hit` | `DEFAULT_PIDS` = `512` in `afr_engine/src/engine/mod.rs`<br>`PIDS_MAX_MAX` = `4 * 1024 * 1024` in `main/src/config/tuning/mod.rs` |
| RN05 | Disk speed of one sandbox | 200 MiB a second to read and as much to write | ⚙️ runner file, `[sandbox] io_mib_per_second`, 1 up | the operating system: one disk serves every run on the host | Disk-heavy runs are slowed; without it one run could starve the others | `DEFAULT_IO_BYTES_PER_SECOND` = `200 * 1024 * 1024` in `afr_cgroup/src/cgroup/mod.rs` |
| RN06 | Time for a sandbox to start, and for a parked one to answer | 10 s; 2 s | ⚙️ runner file, `[sandbox] ready_timeout_seconds` and `park_resume_timeout_seconds`, 1 up | Indy, Nov 27, 2026, for the 2 s; nothing for the 10, which ends only a sandbox that will never answer | The run fails when a new sandbox is late. When a parked one is late, a fresh one starts and the runner logs `sandbox_resume_failed` | `DEFAULT_READY_TIMEOUT` = `Duration::from_secs(10)` in `afr_engine/src/engine/mod.rs`<br>`PARK_RESUME_TIMEOUT` = `Duration::from_secs(2)` in `afr_supervisor/src/config/tuning.rs` |
| RN07 | How far one host is shared | memory promised 4 times over, disk 8 times; 4 sandboxes started ahead; 64 MiB of memory and 256 MiB of write cache set aside for each | ⚙️ runner file, `[firecracker] memory_overcommit`, `disk_overcommit`, `warm_pool`, `monitor_overhead_mib` and `write_cache_mib`, 1 up | Indy, Nov 26 and 27, 2026 | A run waits for another host. See the notes below the table for each key | `MONITOR_OVERHEAD_BYTES` = `64 * MIB`, `WRITE_CACHE_BYTES` = `256 * MIB` in `afr_engine_firecracker/src/config.rs` |
| RN08 | How long an idle sandbox is kept for the next message | 600 s | ⚙️ daemon file, `[runner.sandboxes] max_idle_park_seconds`, 1 up | Indy, Nov 21, 2026 | A later message starts a fresh sandbox. A longer hold keeps more of the host busy | `SANDBOX_PARK_IDLE` = `Duration::from_mins(10)` in `afd_runner/src/timing/mod.rs` |
| RN09 | Runs one host works on at once | 1 until you set it; our own hosts are given 64 | ⚙️ `worker_count` in the policy of `agentsfleet platform runners register --policy FILE`, 1 to 2,147,483,647; no key in either file | nothing; Indy, Nov 21, 2026, removed the ceiling, so the host's memory and disk decide (RN07); Postgres for the most, a whole number's last value | The next run waits for a free worker. A host with too little memory or disk runs fewer and logs `runner_capacity_bounded` | `DEFAULT_WORKERS` = `1` in `af_core/src/limits.rs` |
| RN10 | Silence after which a runner has lost its runs | 45 s | ⚙️ daemon file, `[runner.run] ttl_seconds`, 29 up, then `AGENTSFLEET_RUN_TTL_SECONDS` | Indy, Dec 25, 2026; the heartbeats of RN11 for the least | Its runs go to another runner. The silent runner stops its own sandboxes 9 s earlier. A shorter time finds a dead runner sooner | `HOST_HEARTBEAT_TTL` = `Duration::from_secs(45)`, `HEARTBEAT_SELF_FENCE_MARGIN` = `Duration::from_secs(9)` in `af_core/src/timing/mod.rs` |
| RN11 | Time between two heartbeats of a runner | 15 s | ⚙️ daemon file, `[runner.health] heartbeat_interval_seconds`, 1 to 17 with the other defaults | transport: a heartbeat must land before the link's idle time (RN18) and before RN10 | A slow link that misses three of them meets RN10 | `HOST_HEARTBEAT_INTERVAL` = `Duration::from_secs(15)` in `af_core/src/timing/mod.rs` |
| RN12 | Silence after which a runner is shown offline | 135 s, three times RN10 | ⚙️ daemon file, `[runner.health] offline_after_seconds`, RN10's value up | Indy, Nov 21, 2026 | The dashboard shows the runner offline | `RUNNER_OFFLINE_AFTER` = `RUN_TTL.saturating_mul(3)` in `afd_runner/src/timing/mod.rs` |
| RN13 | Healthy time before a troubled runner gets work again | 45 s; both deployments set 30 | ⚙️ daemon file, `[runner.health] healthy_before_uncordon_seconds`, above RN11 and below RN12 | nothing; it keeps a runner that comes and goes from taking runs | The runner is up but gets no work until then | `UNCORDON_AFTER` = `HEARTBEAT_INTERVAL.saturating_mul(3)` in `afd_runner/src/timing/mod.rs` |
| RN14 | A runner's call to the daemon | 5 sends, 250 ms to 30,000 ms apart, 20 s each | ⚙️ runner file, `[supervisor] daemon_max_attempts`, 1 up, `daemon_initial_backoff_ms`, `daemon_max_backoff_ms`, 1 up and in that order, and `[daemon] call_timeout_seconds`, 13 up | transport: it paces calls to a daemon that is busy or restarting | The call fails. Reconnecting and owed reports are tried for ever | `CALL_TIMEOUT` = `Duration::from_secs(20)` in `afr_supervisor/src/client/http.rs`<br>`daemon_max_attempts` = `5`, `daemon_initial_backoff_ms` = `250`, `daemon_max_backoff_ms` = `30_000` in `afr_supervisor/src/config/runtime.rs` |
| RN15 | Live activity a runner holds while the daemon is busy | 4 batches of 64 KiB, sent every 250 ms; 16 queued progress frames; 5 s to send the last ones; 500 ms for a progress note | ⚙️ runner file, `[daemon] max_activity_batches_held`, 2 up, and `max_activity_batch_kib`, 1 up | transport: the live view must not slow the run | A full batch or queued progress frame is dropped from the live view; the saved answer is whole | `MAX_BATCHES_HELD` = `4`, `MAX_BATCH_BYTES` = `64 * 1024`, `PROGRESS_SEND_TIMEOUT` = `Duration::from_millis(500)` in `afr_supervisor/src/activity/mod.rs`<br>`ACTIVITY_DRAIN_WAIT` = `Duration::from_secs(5)` in `afr_supervisor/src/run_loop/mod.rs`<br>`PROGRESS_QUEUE` = `16` in `afr_supervisor/src/uplink/queues.rs` |
| RN16 | One message between a runner and the daemon | 32 MiB for work and reports; 2 MiB for control | ⚙️ daemon file, `[runner.stream] max_message_mib`, 1 to 32, and `max_control_message_mib`, 1 to 2 | Indy, Nov 20 and 21, 2026 | Chat history loses its oldest turns to fit (CX05); any other larger message is refused. The daemon tells each runner both sizes when it connects | `MESSAGE_BYTES_MAX` = `32 * 1024 * 1024`, `CONTROL_MESSAGE_BYTES_MAX` = `2 * 1024 * 1024` in `af_wire/src/protocol/mod.rs` |
| RN17 | Runner messages waiting in one daemon | 16 MiB of control and 64 MiB of work; 256 requests from one runner, of which 64 work requests, 8 reports and 16 progress notes | ⚙️ daemon file, `[runner.stream.control] max_buffered_bytes`, 12 MiB up, and `[runner.stream.data] max_buffered_bytes`, 64 MiB up, then `AGENTSFLEET_RUNNER_CONTROL_BUFFER_BYTES` and `AGENTSFLEET_RUNNER_DATA_BUFFER_BYTES`; 🔒 for the counts | Indy, Nov 21, 2026 | The sender waits; heartbeats queue behind each other under many runners | `WORK_REQUESTS` = `64`, `REPORT_REQUESTS` = `8`, `PROGRESS_REQUESTS` = `16` in `afd_gateway/src/connection/requests.rs`<br>`PENDING_MAX` = `256` in `af_wire/src/protocol/mod.rs` |
| RN18 | Times and endpoints of the runner link | an answer 5 s; idle 30 s; connecting 2 s over HTTP/3 and 2 s over HTTP/2; opening 3 s; the whole recovery 7 s; the secure handshake 5 s; stream and proxy URLs up to 4,096 bytes | 🔒 | transport: each time must end inside RN10; URL length bounds boot parsing | The runner reconnects, from 100 ms up to 30 s apart, for ever | `STREAM_ANSWER_TIMEOUT` = `Duration::from_secs(5)`, `STREAM_IDLE_TIMEOUT` = `Duration::from_secs(30)`, `STREAM_HTTP3_CONNECT_TIMEOUT` = `Duration::from_secs(2)`, `STREAM_HTTP2_CONNECT_TIMEOUT` = `Duration::from_secs(2)`, `STREAM_OPEN_TIMEOUT` = `Duration::from_secs(3)`, `STREAM_RECOVERY_BUDGET` = `Duration::from_secs(7)` in `af_core/src/timing/mod.rs`<br>`text` = `length(bytes, min = 1, max = 4096)` in `af_stream/src/endpoint.rs`<br>`HANDSHAKE_TIMEOUT` = `std::time::Duration::from_secs(5)` in `af_stream/src/lib.rs`<br>`value` = `length(bytes, min = 1, max = 4096)` in `af_stream/src/proxy/mod.rs` |
| RN19 | One network packet to a runner | 1,232 bytes | ⚙️ daemon file, `[runner.listener] max_udp_payload_bytes`, 1,200 to 65,507, then `AGENTSFLEET_RUNNER_MAX_UDP_PAYLOAD_BYTES` | transport: the smallest path the IPv6 standard allows carries 1,280 bytes | A path that carries less drops the packet, and the link never opens over HTTP/3 | `IPV6_MIN_MTU` = `1280`, `MAX_BYTES` = `65_507` in `af_stream/src/mtu.rs` |
| RN20 | Sandbox networks on one host | 254 | 🔒 | the operating system: the host's private address plan | The 255th sandbox on a host does not start | `SLOTS` = `254` in `afr_firewall/src/egress/slot.rs` |
| RN21 | Time a stopping runner gives its open runs | 275 s | 🔒 | the operating system: EX05 `TimeoutStopSec=300` minus last heartbeat, engine stop grace, and teardown margin | Open runs keep heartbeating (`closing = true`), finished durable tasks still capture final state, and remaining runs move to another runner at 275 s | `SHUTDOWN_GRACE` = `std::time::Duration::from_secs(275)` in `afr_supervisor/src/shutdown.rs` |
| RN22 | Waits on the host's kernel | 200 looks to freeze or thaw a sandbox, 400 and 1,000 looks for its processes to end, all 5 ms apart; 40 looks (0.2 s) to remove their group; 2.5 s and 7 more tries for a disk device; 16 leftover mounts | 🔒 | the operating system: a task stuck in the kernel would block for good | The sandbox is refused or left for cleanup, and the run fails | `SETTLE_POLL` = `Duration::from_millis(5)`, `SETTLE_TRIES` = `200` in `af_cgroup/src/freezer/mod.rs`<br>`DRAIN_POLL` = `Duration::from_millis(5)`, `DRAIN_TRIES` = `400`, `RMDIR_TRIES` = `40` in `af_cgroup/src/subcgroup/mod.rs`<br>`DRAIN_POLL` = `Duration::from_millis(5)`, `DRAIN_TRIES` = `1_000` in `afr_cgroup/src/cgroup/mod.rs`<br>`ATTACH_RETRIES` = `7` in `afr_image/src/toolbox/loop_device/mod.rs` |
| RN24 | Waiting turns looked at in one assignment pass | 64 | ⚙️ daemon file, `[runner.scheduling] turns_per_assignment_pass`, 1 up | Postgres: one transaction's batch | The rest are taken in the next pass | `MAX_CANDIDATES_PER_POLL` = `64` in `afd_fleet/src/run/assign/mod.rs` |
| RN25 | Assignments worked on at once after a wake link restart, recovery scan pages, and longest wait to restore a bus subscription | 8; up to 4 extra pages per host; 5 s | ⚙️ daemon file, `[runner.scheduling] max_concurrent_recovery_assignments`, 1 up, then `AGENTSFLEET_RECOVERY_CONCURRENT_ASSIGNMENTS`, and `max_subscription_repair_backoff_seconds`, 1 up; 🔒 for the 4 extra pages | Postgres: the load of the catch-up | Waiting work reaches runners more slowly after a restart | `EXTRA_PAGES_PER_HOST` = `4` in `afd_gateway/src/scheduler/recovery/drain.rs`<br>`REPAIR_BACKOFF_MAX` = `std::time::Duration::from_secs(5)` in `afd_gateway/src/scheduler/subscriptions.rs` |
| EX05 | A runner service that is told to stop or restarts | 300 s for the runner and 30 s for its telemetry collector, then killed; 5 s between restarts; a runner whose token was refused is never restarted | 🔒 in the service file | nothing for the 300 s, which lets a run finish; no restart changes a refused token | A run longer than 5 minutes moves to another runner on every runner deploy. After you uncordon a refused runner, run `sudo systemctl restart agentsfleet-runner` | `TimeoutStopSec`, `RestartSec`, `deploy/baremetal/agentsfleet-runner.service`; `deploy/baremetal/otelcol-runner.service` |

A daemon accepts any number of runner connections, and a run has no longest running time.
Each host keeps its 2 newest tool images.

<a id="firecracker"></a>

Change a `[firecracker]` key for these reasons.

- `memory_overcommit`: lower it if hosts run out of memory under load; raise it if they sit idle while runs are refused.
- `disk_overcommit`: lower it if hosts run out of disk under load; raise it if they refuse runs with disk to spare.
- `warm_pool`: raise it if the first tool call waits for a sandbox to start; lower it if idle ones leave too little room.
- `monitor_overhead_mib`: raise it if the host runs out of memory at full load; lower it if the host refuses runs with memory to spare.
- `write_cache_mib`: raise it if heavy disk writes cause the host to kill monitors; lower it if write bursts leave too little memory for the host.

Every build reads this section, and only the Firecracker engine uses it (`runner/main/src/config/firecracker.rs`).

Other settings:

| Setting | File | Default | Change it when… |
|---|---|---|---|
| `[firecracker] firecracker` | runner | `/usr/local/bin/firecracker` | The host installs the virtual machine monitor elsewhere |
| `[firecracker] jailer` | runner | `/usr/local/bin/jailer` | The host installs the jailer elsewhere |
| `[firecracker] kernel` | runner | `/usr/local/lib/agentsfleet/vmlinux` | The host keeps the guest kernel elsewhere |
| `[firecracker] initrd` | runner | `/usr/local/lib/agentsfleet/guest.cpio` | The host keeps the guest's initial file system elsewhere |
| `[firecracker] first_jail_id` | runner | 600,100,001 | Another service uses these user and group IDs. Each running sandbox needs its own ID in the range |
| `[runner.listener] address` | daemon | `AGENTSFLEET_RUNNER_STREAM_LISTEN_ADDR`, then `[::]:4443` | Runners must reach the daemon on another address or port |
| `[runner.listener] tls_cert_file` | daemon | `AGENTSFLEET_RUNNER_STREAM_TLS_CERT_FILE`; one of the two is required | The certificate chain moves |
| `[runner.listener] tls_key_file` | daemon | `AGENTSFLEET_RUNNER_STREAM_TLS_KEY_FILE`; one of the two is required | The private key moves |

The daemon refuses these retired keys at boot: `[runners]` (now `[runner.stream]` and `[runner.scheduling]`), `fallback_renewals_in_flight` (replaced by heartbeats) and `FUNDS_CHECK_TICKS` (replaced by usage reports).

## Daemon, requests and live streams

| Row | Limit | Value | Set with | What forces it | When you meet it | Source |
|---|---|---|---|---|---|---|
| DM01 | Requests one daemon serves at once | 256 | ⚙️ daemon file, `[server] max_in_flight_requests`, 1 up, then `AGENTSFLEET_MAX_IN_FLIGHT_REQUESTS` | the operating system and Postgres: sockets and the connection pool | `429 UZ-API-001` with `Retry-After: 1` (the app and CLI automatically retry once on safe/idempotent requests). Raise it when the host has room; lower it if requests get slower | `DEFAULT_MAX_IN_FLIGHT` = `NonZeroUsize::new(256).unwrap()`, `RETRY_AFTER_SECONDS` = `1` in `afd_http/src/in_flight.rs`<br>`requests` = `custom(\|value: &NonZeroUsize, &()\| maximum::<{ Semaphore::MAX_PERMITS }>(value.get()))` in `main/src/preflight/runtime.rs` |
| DM02 | Live streams one daemon holds open | 256 | ⚙️ daemon file, `[server] max_sse_streams`, 1 up, then `SSE_MAX_STREAMS` | Indy, Sep 29, 2026; the operating system's open-file limit | `503 UZ-API-002`; each open tab uses one. Lower it if streams take too much memory | `MAX_STREAMS_DEFAULT` = `256` in `afd_sse/src/stream_limit.rs` |
| DM03 | Size of one request | 1 MiB; 12,599,296 bytes for a route that carries text (CH01); 32 MiB for a message with files and for a runner's routes | ⚙️ daemon file, `[server] max_request_body_mib`, 1 up, for the 1 MiB; 🔒 for the others | Indy, Nov 22, 2026 | `413`. An outside service's webhook past 1 MiB is lost, so raise it if deliveries are refused. Lower it if large requests use too much memory | `DEFAULT_MAX_REQUEST_BODY_BYTES` = `MIB` in `afd_http/src/body.rs`<br>`TEXT_BODY_BYTES_MAX` = `af_validate::TEXT_MAX_JSON_BYTES + REQUEST_FIELDS_ALLOWANCE_BYTES` in `afd_http/src/handler/setup_input.rs` |
| DM04 | Time to send a request, and size of its headers | 300 s for the headers and then 300 s for the body; 16 KiB of headers | ⚙️ daemon file, `[server] read_timeout_seconds`, 1 up; 🔒 for the 16 KiB | Indy, Nov 22, 2026: a stalled sender would hold a socket for good | The connection closes, as an idle one does after the same time; longer headers get `431`. A reply is never timed | `DEFAULT_READ_TIMEOUT` = `Duration::from_secs(300)`, `MAX_REQUEST_HEADER_BYTES` = `16 * 1024` in `afd_api/src/server.rs` |
| DM05 | Rows in one page of a list | 50 when none is asked; 100 at most; 1 MiB of schedule text per page | ⚙️ daemon file, `[server] default_page_size` and `max_page_size`, 1 up; 🔒 for the 1 MiB schedule text page budget | Postgres: one query's cost | A `next_cursor` leads to the rest (a single schedule past 1 MiB returns on its own page); the CLI auto-pages when `--limit` exceeds 100, and raw API callers past 100 read "limit must be between 1 and 100" | `SERVER_PAGE_MAX` = `100` in `cli/src/lib/every-page.ts`<br>`PAGE_TEXT_BYTES` = `1024 * 1024` in `afd_cron/src/store/mod.rs`<br>`DEFAULT_LIMIT` = `50`, `MAX_LIMIT` = `100` in `af_core/src/paging/mod.rs` |
| DM06 | Silence on a live stream | a keep-alive every 15 s | 🔒 | transport: it is how a closed browser is noticed | Never; the app counts three missed ones as a lost stream (AP03) | `KEEP_ALIVE_INTERVAL` = `Duration::from_secs(15)` in `afd_sse/src/lib.rs` |
| DM07 | Fleets told of one change at once, and messages held for a slow reader | 16; 4,096 | ⚙️ daemon file, `[server] max_live_activity_notices`, 1 up; 🔒 for the 4,096 | nothing for the 16, which paces; memory for the 4,096 | Live activity lags behind runs. A reader that falls behind is told it missed some and reads them again | `channel_capacity` = `4_096`, `subscription_capacity` = `4_096` in `afd_bus/src/nats/tuning.rs` |
| DM08 | Stopping a daemon | 15 s for open requests; 10 s shared concurrently across all background tasks; 8 s to send the last telemetry; 2 s for stuck work | ⚙️ daemon file, `[server] drain_timeout_seconds`, 6 up, and `background_task_join_timeout_seconds`, 9 up; 🔒 for the rest | the operating system: the host kills the process after its own wait (DP01) | Background tasks share one 10 s deadline so `15 + 10 + 2 = 27 s` fits inside DP01 (30 s); requests still open at 15 s are cut off, and the log names background work that did not stop | `BLOCKING_SHUTDOWN_GRACE` = `Duration::from_secs(2)` in `main/src/cli.rs`<br>`DRAIN_TIMEOUT` = `Duration::from_secs(15)` in `main/src/serve/drain/mod.rs`<br>`FLUSH_BUDGET` = `Duration::from_secs(8)` in `main/src/serve/exporting.rs`<br>`JOIN_TIMEOUT` = `Duration::from_secs(10)` in `main/src/supervisor/mod.rs` |
| DM09 | Answer of Postgres and the bus to a health check | 2 s | 🔒 | the host: it must be shorter than the host's own check (DP02) | `/readyz` answers `503`, and the host sends no requests there | `PROBE_TIMEOUT` = `Duration::from_secs(2)` in `main/src/probes.rs` |
| DM10 | Values in one message from an AI app | 19,686 | 🔒 | the operating system: each value takes up to 640 bytes of memory while it is read | "The message holds too many values" | `PARSED_VALUE_BYTES` = `640` in `afd_api/src/mcp/message.rs` |
| DM11 | A value used only to find something | page cursor 4,096 bytes; event type 64; time in a billing filter 64; a `since` further back than 365,000 days reads as that | 🔒 | nothing; every real value is shorter | Refused with the number | `event_type` = `inner(length(bytes, min = 1, max = 64), custom(af_validate::nul_free))` in `afd_api_tenant/src/handler/fleet/message/mod.rs`<br>`INSTANT_MAX_BYTES` = `64` in `afd_api_tenant/src/handler/tenant/billing_report/input/mod.rs`<br>`MAX_CURSOR_BYTES` = `af_validate::TEXT_MAX_CHARS` in `afd_credential/src/catalogue/types.rs` |
| DM12 | Short names | fleet, secret, provider and bus namespace 64 bytes; restricted resource 128; 3 tries at a workspace name we make up before falling back to its UUID suffix | 🔒 | transport: a fleet or a provider is a part of an address; nothing gives 64 exactly | Refused with the number and the letters allowed. After 3 made-up workspace names that are taken, creation deterministically appends the workspace UUID tail instead of failing | `name` = ` length(bytes, min = 1, max = 128), custom(nul_free), custom(valid_resource_name) ` in `afd_api_wire/src/access/mod.rs`<br>`PROVIDER_MAX_BYTES` = `64` in `afd_api_wire/src/admin_catalogue.rs`<br>`NAME_MAX_BYTES` = `64` in `afd_api_wire/src/fleet/input/mod.rs`<br>`MAX_NAMESPACE_BYTES` = `64` in `afd_bus/src/nats/config.rs`<br>`GENERATED_ATTEMPTS` = `3` in `afd_tenant/src/workspace/directory.rs`<br>`MAX_NAME_BYTES` = `64` in `afd_vault/src/secret.rs`<br>`MAX_NAME_LEN` = `64` in `af_fleet_runtime/src/name/mod.rs`<br>`name` = `length(bytes, min = 1, max = 128), custom(nul_free)` in `af_wire/src/access_verb/mod.rs` |

Longer names are held only by Postgres; see DB10.

Other settings:

| Setting in the daemon file | Default | Change it when… |
|---|---|---|
| `[server] port` | `PORT`, then 3000 | You serve on another port. The `serve --port` flag takes precedence |
| `[server] api_url` | `API_URL` | The public API address changes |
| `[server] app_url` | `APP_URL` | The public app address changes |
| `[mcp] resource_url` | unset, or `MCP_RESOURCE_URL` | You want AI apps to connect. Use `https://<host>/mcp` exactly. Unset serves no MCP route |

## Database and bus

The daemon keeps every lasting fact in Postgres and sends live messages over NATS.
See [Precedence](#precedence) for overrides from environment variables and role settings.

| Row | Limit | Value | Set with | What forces it | When you meet it | Source |
|---|---|---|---|---|---|---|
| DB01 | Database connections of one daemon | 20, which is 80 shared by 4 daemons; both deployments set 100 for requests and 1 for migrations | ⚙️ daemon file, `[database] max_connections`, or the same key under `[database.api]` or `[database.migration]`, 1 to 262,143 | Postgres: its own `max_connections`, which it never lets pass 262,143; Indy, Dec 7, 2026, for the 100 | Requests wait for a connection (DB03) | `POSTGRES_CONNECTIONS_MAX` = `262_143` in `afd_db/src/config/budget.rs`<br>`SERVICE_CONNECTION_BUDGET` = `80` in `afd_db/src/config/sizing.rs`<br>`max_connections` = `range(min = 1, max = afd_db::config::POSTGRES_CONNECTIONS_MAX)` in `main/src/config/settings/database.rs` |
| DB02 | Connections kept open when idle | 1 in 4 of DB01, and at least 1; both deployments set 1 for requests and 0 for migrations | ⚙️ daemon file, `[database] min_connections`, 1 up, or the same key under a role, 0 up; at most DB01 | Postgres: idle connections use its slots | The first requests after a quiet spell are slow | `WARM_FRACTION` = `4` in `afd_db/src/config/sizing.rs` |
| DB03 | Wait for a free connection | 5 s | ⚙️ daemon file, `[database] acquire_timeout_seconds`, 1 up; under a role `acquire_timeout_ms`, 1 up | nothing; a caller should hear of a full pool rather than hang | `UZ-INTERNAL-001`, seen when load spikes | `ACQUIRE_TIMEOUT_DEFAULT` = `Duration::from_secs(5)` in `afd_db/src/config/sizing.rs` |
| DB04 | Time to connect to Postgres | 10 s | ⚙️ daemon file, `[database] connect_timeout_seconds`, 1 up; under a role `connect_timeout_ms`, 1 up | transport: a dead address never answers | The daemon does not start when Postgres is slow or far away | `CONNECT_TIMEOUT_DEFAULT` = `Duration::from_secs(10)` in `afd_db/src/config/sizing.rs` |
| DB05 | Life of a connection | closed after 10 minutes idle; replaced after 30 minutes; tested after 1,000 ms of idleness | ⚙️ daemon file, `[database] idle_timeout_minutes` and `max_connection_lifetime_minutes`, 1 up; under a role `idle_timeout_seconds`, `max_lifetime_seconds`, 1 up, and `ping_after_idle_ms`, below the idle time | Postgres: idle connections use its slots, and an old one still points at a failed server | Never in a request. Lower the 30 minutes if a Postgres failover is picked up late; lower the test if connections fail on first use | `IDLE_TIMEOUT` = `Duration::from_mins(10)`, `MAX_LIFETIME` = `Duration::from_mins(30)` in `afd_db/src/pool/mod.rs` |
| DB06 | Wait for the migration lock | 30 tries, 1,000 ms apart | ⚙️ daemon file, `[database.migration] lock_max_attempts`, and `lock_retry_interval_ms`, 1 up | Postgres: a deploy must not hang behind another replica | The deploy fails because another replica holds the lock | `lock_max_attempts` = `30`, `lock_retry_interval_ms` = `1000` in `main/src/config/settings/database.rs` |
| DB07 | One database statement, its wait for a row lock, and one read of a task list | 5 s; 2 s; 5 s with the wait for a connection | 🔒 | Indy, Nov 6, 2026; Postgres: a stalled statement holds its connection | The request answers `503` and may be tried again; the page shows an error | `LOCK_TIMEOUT` = `"2000ms"`, `STATEMENT_TIMEOUT` = `"5000ms"` in `afd_db/src/login.rs`<br>`READ_TIMEOUT` = `Duration::from_secs(5)` in `afd_fleet/src/durable_task/fetch.rs` |
| DB08 | One message on the bus, and the times around it | 128 KiB: 64 KiB of text in a 64 KiB envelope; 250 ms to send; 5 s to connect; 2 s of messages counted as missed after a break, for 4,096 fleets | 🔒 | transport: the bus server's `max_payload`, checked at boot | A longer final reply is fetched instead of sent. A daemon that cannot reach the bus does not start (`UZ-STARTUP-004`) | `TAIL_BATCH_BYTES` = `64 * 1024` in `afd_bus/src/lib.rs`<br>`connect_timeout_ms` = `5_000`, `publish_deadline_ms` = `250`, `debt_subjects_max` = `4_096` in `afd_bus/src/nats/tuning.rs` |
| DB09 | Fleets waiting in a daemon's wake-up queue | 1,024 | ⚙️ daemon file, `[nats] wake_queue_capacity_fleets`, then `AGENTSFLEET_RUNNER_WAKE_QUEUE_CAPACITY`, 1 up | Indy, Dec 25, 2026; the operating system: memory | A wake-up is evicted under load; the work stays in Postgres and is found a little later | `DEFAULT_WAKE_QUEUE_CAPACITY` = `1_024` in `afd_bus/src/wake/config.rs` |
| DB10 | Text Postgres keeps in an index | 2,668 bytes for a workspace name, an API key's name, a registered subagent type name, a trigger's source and a repository; 2,676 for a runner host or a goal-check revision; 2,647 for a send's retry key; 2,595 for a model's identifier | 🔒 | Postgres: an index entry holds 2,704 bytes, less the columns beside the text | Refused with the number | `repository` = ` length(bytes, min = 3, max = INDEXED_TEXT_MAX_BYTES), custom(nul_free), custom(valid_repository_for(&self.provider)) `, `repository` = ` length(bytes, min = 3, max = INDEXED_TEXT_MAX_BYTES), custom(nul_free), custom(valid_repository_for(&self.provider)) ` in `afd_api_wire/src/access/mod.rs`<br>`name` = `length(bytes, max = INDEXED_TEXT_MAX_BYTES)` in `afd_tenant/src/workspace/name/mod.rs`<br>`source` = `inner( length(bytes, min = 1, max = INDEXED_TEXT_MAX_BYTES), custom(slug), custom(is_not_reserved_source) )`, `source` = `inner(length(bytes, min = 1, max = INDEXED_TEXT_MAX_BYTES))` in `af_fleet_runtime/src/config/raw/trigger.rs`<br>`REVISION_MAX_BYTES` = `2704 - 8 - 16 - 4` in `af_wire/src/decision/mod.rs`<br>`MODEL_ID_MAX_BYTES` = `2704 - 8 - 16 - 16 - 4 - 65` in `af_wire/src/inference.rs`<br>`INDEXED_TEXT_MAX_BYTES` = `2704 - 8 - 16 - 8 - 4` in `af_wire/src/memory.rs`<br>`HOST_ID_MAX_BYTES` = `2704 - 8 - 16 - 4` in `af_wire/src/runner/rules.rs`<br>`OPERATION_ID_MAX_BYTES` = `2704 - 8 - 8 - 4 - 37` in `af_wire/src/turn/steer.rs` |
| EX06 | A whole number in a database column | 2,147,483,647 for a count, 9,223,372,036,854,775,807 for bytes and money | 🌐 | Postgres: the width of the column | The write fails | the schema files under `afd_db/schema/` |

The keys under `[database]` apply to both roles, and a role's own key overrides them for that role.

Other settings:

| Setting in the daemon file | Default | Change it when… |
|---|---|---|
| `[nats] dev_namespace` | `AGENTSFLEET_DEV_NAMESPACE` | Several developers share one NATS cluster. It holds letters, digits, `-` and `_` (DM12) |

## Sign-in and secrets

The identity provider signs people in.
Its public signing keys, a JSON Web Key Set (JWKS), prove that a sign-in is real.

| Row | Limit | Value | Set with | What forces it | When you meet it | Source |
|---|---|---|---|---|---|---|
| AU01 | Life of a link that connects an outside app | 10 minutes | ⚙️ daemon file, `[auth] oauth_state_ttl_minutes`, 1 up | security: an unused link must die | The link no longer works, and you start the connection again | `STATE_TTL_SECONDS` = `600` in `afd_app/src/registry/mod.rs` |
| AU02 | One call to the identity provider, and one fetch of its signing keys | 5 s; 5 s | ⚙️ daemon file, `[auth] identity_timeout_seconds` and `jwks_fetch_timeout_seconds`, 1 up | transport: a provider that never answers would hold every sign-in | The request answers that sign-in is unavailable | `PROVIDER_TIMEOUT` = `Duration::from_secs(5)`, `KEY_SET_TIMEOUT` = `Duration::from_secs(5)` in `main/src/identity/oidc.rs` |
| AU03 | Age of the signing keys the daemon trusts | 6 hours; 15 minutes longer while the provider is down; fetched at most every 30 s | ⚙️ daemon file, `[auth] jwks_cache_hours`, `jwks_stale_grace_minutes` and `jwks_min_refresh_seconds`, 1 up | security: a withdrawn key must stop working | Sign-in fails once the grace ends. Lower the hours if the provider changes keys more often; raise the 30 s if unknown keys cause too many fetches | `DEFAULT_TTL` = `Duration::from_hours(6)`, `STALE_GRACE` = `Duration::from_mins(15)`, `REFRESH_MIN_INTERVAL` = `Duration::from_secs(30)` in `afd_identity/src/jwks/cache.rs` |
| AU04 | Age of a person's permissions and of an API key's check | 1 minute, and 15 minutes while the provider is down; 60 s | 🔒 | security: past it, nobody could confirm a withdrawal | A removed person or key keeps working for up to 1 minute. After 15 minutes without the provider, requests are refused | `DEFAULT_VERIFY_TTL` = `Duration::from_secs(60)` in `afd_identity/src/api_keys/mod.rs`<br>`DEFAULT_TTL` = `Duration::from_mins(1)`, `DEFAULT_STALE_CEILING` = `Duration::from_mins(15)` in `afd_identity/src/capability.rs` |
| AU05 | Reply read from the identity provider, a webhook's key set or the notification service | 1 MiB | 🔒 | Indy, Dec 25, 2026: the one size for a small request (DM03) | A larger reply is refused, and the sign-in or the check fails | `MAX_JWKS_BYTES` = `1024 * 1024` in `afd_app/src/webhook_jwks.rs`<br>`USER_MAX_RESPONSE_BYTES` = `1024 * 1024` in `afd_identity/src/provider.rs`<br>`MAX_REPLY_BYTES` = `1024 * 1024` in `af_providers/src/notify/pushover.rs` |
| AU06 | Signing key the daemon accepts | 256 to 1,024 bytes, which is 2,048 to 8,192 bits | 🔒 | security, and the signature library's own range | Sign-in fails for a key outside it | `MIN_MODULUS_BYTES` = `256`, `MAX_MODULUS_BYTES` = `1024` in `afd_identity/src/jwks/key_set.rs` |
| AU07 | Life of an outside app's token | a GitHub App token 60 minutes; 5 minutes when an app names none; renewed 1 minute early by the daemon and 30 s early by a runner; a GitHub App's proof 10 minutes | ⚙️ daemon file, `[apps] github.installation_token_ttl_minutes`, 1 to 60, and `[credentials] assumed_token_ttl_minutes`, 1 up; 🔒 for the rest | the provider: GitHub's own most is 60 and 10 minutes | Never; the daemon gets a new token | `JWT_LIFETIME` = `Duration::from_mins(10)` in `afd_credential/src/credential/github/api.rs`<br>`INSTALLATION_TOKEN_TTL` = `Duration::from_hours(1)` in `afd_credential/src/credential/github/exchange.rs`<br>`DEFAULT_ACCESS_TTL` = `Duration::from_mins(5)` in `afd_credential/src/credential/oauth/mod.rs`<br>`HOUR_MINUTES` = `60` in `main/src/config/tuning/apps.rs` |
| AU08 | Tokens, model keys, subjects and API keys held in memory | 8,192 tokens; 1,024 platform keys, each for 5 minutes; 4,096 capability subjects; 10,000 verified API keys | ⚙️ daemon file, `[credentials] token_cache_count`, 1 up, and `platform_key_cache_minutes`, 1 up; 🔒 for the rest | the operating system: memory; security for the 5 minutes | A replaced platform key still serves runs for up to 5 minutes. An evicted token, subject or key is fetched again | `MAX_CACHED_TOKENS` = `8192` in `afd_credential/src/credential/broker/mod.rs`<br>`PLATFORM_KEY_ENTRIES` = `1_024`, `PLATFORM_KEY_TTL` = `Duration::from_mins(5)` in `afd_credential/src/provider/cache/mod.rs`<br>`MAX_CACHED_KEYS` = `10_000` in `afd_identity/src/api_keys/mod.rs`<br>`MAX_CACHED_SUBJECTS` = `4096` in `afd_identity/src/capability.rs` |
| AU09 | Life of an invitation, and of the retry key of a fleet's creation | 7 days; 24 hours | 🔒 for the invitation; ⚙️ daemon file, `[fleet.create] replay_window_hours`, 1 up | security: a sign-up link must die; storage for the retry key | The invitation must be sent again. After 24 hours the same request creates a second fleet | `INVITE_VALID_DAYS` = `7` in `afd_tenant/src/team/invitation/mod.rs` |
| AU10 | Email address of an invited person | 254 bytes | 🔒 | the mail standard, RFC 5321 | Refused | `MAX_LEN` = `254` in `afd_tenant/src/team/email.rs` |

A secret's value and an approval note follow CH01.
Within the window of AU09, a repeated request with the same `operation_id` returns the first fleet.
See [API resources](./api_resources.md#shared-wire-rules) for retry errors.

Other settings:

| Setting in the daemon file | Default | Change it when… |
|---|---|---|
| `[identity] provider` | `IDENTITY_PROVIDER` | You sign people in with another supported provider |
| `[identity] issuer` | `OIDC_ISSUER` | The identity provider changes |
| `[identity] audience` | `OIDC_AUDIENCE` | The API's public address changes |
| `[identity] client_id` | `OIDC_CLIENT_ID` | The public OAuth 2.0 application of the command line changes |
| `[identity] jwks_url` | `OIDC_JWKS_URL` | Signing keys move |
| `[identity] api` | `CLERK_API_BASE` | The identity provider's management API address changes |
| `[identity] platform_admin_workspace_id` | `PLATFORM_ADMIN_WORKSPACE_ID` | The system workspace that holds platform keys and default models changes. It holds no fleet: the daemon refuses to start with `UZ-STARTUP-006` if it does, or if a default comes from elsewhere |

## Apps and webhooks

<a id="apps"></a>

| Row | Limit | Value | Set with | What forces it | When you meet it | Source |
|---|---|---|---|---|---|---|
| CN01 | Age of a signed webhook | 300 s | 🔒 | security: the senders' own replay window | An older one is refused | `MAX_DRIFT_SECONDS` = `300` in `af_webhook/src/freshness.rs` |
| CN02 | Fetching the keys that prove a webhook | 4 s; at most every 30 s; kept 6 hours, for 16 senders | 🔒 | security: a slow sender must not stall every webhook | The webhook is answered as unavailable for now, and the sender must send it again | `JWKS_TTL` = `Duration::from_hours(6)`, `JWKS_REFRESH_MIN_INTERVAL` = `Duration::from_secs(30)`, `JWKS_FETCH_TIMEOUT` = `Duration::from_secs(4)` in `afd_app/src/webhook_jwks.rs` |
| CN03 | Tries to post one answer to an outside app | 3, with waits of 200 ms to 800 ms | ⚙️ daemon file, `[outbound.retries] max_attempts`, `initial_backoff_ms` and `max_backoff_ms`, 1 up, the first no longer than the second | Indy, Nov 21, 2026 | After the last try the answer is never posted; the chat keeps it. Longer waits delay the answers behind it | `initial_backoff_ms` = `200`, `max_backoff_ms` = `800`, `DELIVERY_ATTEMPTS` = `3`, `FIRST_DELAY` = `Duration::from_millis(200)`, `MAX_DELAY` = `Duration::from_millis(800)` in `afd_outbound/src/retry.rs` |
| CN04 | Time for one post, and answers waiting for one place | 5 s; 8 posts at once; 32 answers waiting; 30 s before another daemon takes over a stopped one's answer | ⚙️ daemon file, `[apps] slack.post_timeout_seconds`, 1 up, for a Slack post; 🔒 for the rest | nothing for the 5 s, which must end before the daemon stops (DM08); memory for the queue | The post is tried again under CN03; a thirty-third answer waits | `CLAIM_TTL` = `Duration::from_secs(30)` in `afd_outbound/src/delivery/mod.rs`<br>`IN_FLIGHT_DELIVERIES` = `8`, `LANE_DEPTH` = `32` in `afd_outbound/src/lanes/mod.rs`<br>`DEFAULT_POST_DEADLINE` = `Duration::from_secs(5)` in `afd_outbound/src/marker.rs`<br>`POST_DEADLINE` = `std::time::Duration::from_secs(5)` in `afd_outbound/src/slack/mod.rs` |
| CN05 | Looking for an answer that was already posted | 3 s; 100 comments a page, and 200 messages in Slack | ⚙️ daemon file, `[apps] slack.answer_check_timeout_seconds`, 1 up, for Slack; 🔒 for GitHub, Linear, Jira and Zoho | nothing; with CN04 it must end before the daemon stops | In Slack the answer may appear twice. Elsewhere the post is tried again under CN03 | `ANSWER_CHECK_DEADLINE` = `Duration::from_secs(3)` in `afd_app/src/slack/answered/mod.rs`<br>`DEFAULT_CHECK_DEADLINE` = `Duration::from_secs(3)` in `afd_outbound/src/marker.rs`<br>`PAGE_SIZE` = `100` in `afd_outbound/src/protocols/mod.rs` |
| CN06 | Reading the Slack thread around a mention | 1,500 ms, 200 messages a page | ⚙️ daemon file, `[apps] slack.thread_read_timeout_ms`, 1 up; 🔒 for the 200 | the provider: Slack sends an event again after 3 s | The fleet reads the pages that arrived and "The newest messages of this thread were not read" | `READ_DEADLINE` = `Duration::from_millis(1_500)` in `afd_app/src/slack/replies/mod.rs` |
| CN07 | Text of one Slack message | 40,000 characters | 🌐 | the provider: Slack's documented limit | Answers past 40,000 escaped characters split cleanly between whole entities across consecutive threaded messages without truncation | `TEXT_MAX_CHARS` = `40_000` in `afd_outbound/src/slack/escape/mod.rs` |
| CN08 | Other calls to outside apps | an email 10 s; a token exchange 10 s; registering a webhook 4 s; a push notification 12 s and the check of its key 10 s; a fleet's own message 12 s | ⚙️ daemon file, `[apps] mail.send_timeout_seconds`, 1 up; 🔒 for the rest | transport: each must end inside the runner's 20 s call (RN14), or the model sends it twice | The call fails and says which app did not answer | `VALIDATE_TIMEOUT` = `Duration::from_secs(10)` in `afd_app/src/subscription.rs`<br>`REGISTRATION_TIMEOUT` = `Duration::from_secs(4)` in `afd_app/src/webhook_reg.rs`<br>`MAIL_SEND_DEADLINE` = `Duration::from_secs(10)` in `afd_mail/src/mailer/mod.rs`<br>`EXCHANGE_TIMEOUT` = `Duration::from_secs(10)` in `main/src/credentials.rs`<br>`MESSAGE_DELIVERY_DEADLINE` = `Duration::from_secs(12)` in `af_wire/src/message_verb/mod.rs`<br>`NOTIFY_DEADLINE` = `Duration::from_secs(12)` in `af_wire/src/notify/mod.rs` |
| CN09 | Identifiers an outside app gives us | Slack channel 80 Unicode characters; Slack user ID 64 bytes; GitHub repository owner or name 100 bytes; GitHub installation 20 digits; app account 256 bytes; an app's error code 64 | 🔒 | the provider: Slack (80 chars), GitHub (100-char repo segment, unsigned 64-bit installation ID); nothing for the rest, which are far above what apps issue | The webhook or connection is refused; a long error code is left out of the log | `MAX_ACCOUNT_ID_BYTES` = `256` in `afd_api_ingress/src/handler/events/mod.rs`<br>`MAX_GITHUB_SEGMENT_BYTES` = `100` in `afd_api_tenant/src/handler/app/github.rs`<br>`MAX_INSTALLATION_ID_LEN` = `20` in `afd_app/src/github/mod.rs`<br>`value` = `length(bytes, min = 2, max = 64), pattern(r"^[UW][A-Z0-9]+$")` in `afd_app/src/grant/parse/mod.rs`<br>`SLACK_CHANNEL_NAME_MAX_CHARS` = `80` in `afd_app/src/slack/channels.rs` |
| CN11 | Slack channels one fleet answers in | 1 | 🔒 | Indy's product rule: one fleet holds one Slack channel | A second channel is refused; use a second fleet | `MENTION_CHANNELS` = `1` in `af_fleet_runtime/src/config/raw/mod.rs` |
| CN12 | Container registry a runner may use | 259 bytes | 🔒 | the internet name standard: 253 for the host, and a port | Refused | `REGISTRY_ENTRY_MAX_BYTES` = `259` in `af_wire/src/runner/rules.rs` |

Every event of a batched webhook is processed, and every API key is listed.
The daemon renews an outside app's webhook when it is due, which for Jira is after 15 of its 30 days.

A fleet may hold one trigger of a kind for each source.
One outside account, such as a Slack team or a GitHub installation, connects to one organization.

Other settings:

| Setting in the daemon file | Default | Change it when… |
|---|---|---|
| `[apps] slack_api_url` | `SLACK_API_URL` | Tests point Slack calls at a stub |

## Billing

The daemon checks `billing.wallets.balance_nanos > 0` before it admits a run and settles usage in Postgres through `billing.usage_events_settle()`.
See [billing](./billing.md) for how the daemon settles charges.

| Row | Limit | Value | Set with | What forces it | When you meet it | Source |
|---|---|---|---|---|---|---|
| BL01 | Credit needed to run | above zero; a run is priced at 100 input and 100 output tokens before it starts | 🔒 | Indy, Dec 10, 2026: the wallet is the only stop | A run is refused, and a running one ends at its next check, when the wallet is empty | `ESTIMATE_FLOOR_INPUT_TOKENS` = `100`, `ESTIMATE_FLOOR_OUTPUT_TOKENS` = `100` in `afd_billing/src/nanos.rs` |
| BL02 | Model prices held in memory | 1,024 | ⚙️ daemon file, `[billing] price_book_cache_count`, 1 up | the operating system: memory | Never; a price that is not held is read again | `PRICE_BOOK_CAPACITY` = `1_024` in `afd_fleet/src/run/cache/mod.rs` |

No fleet has a spending limit of its own.
A new account gets 25 US dollars of credit, and running time costs 0.0001 US dollars a second (Indy, May 31, 2026).

## Telemetry

Telemetry leaves over the OpenTelemetry Protocol (OTLP), the format for traces, logs and metrics.
Nothing here can stop a run.

| Row | Limit | Value | Set with | What forces it | When you meet it | Source |
|---|---|---|---|---|---|---|
| TE01 | Runners that get their own metric series | 4,096 | ⚙️ daemon file, `[telemetry] max_metric_series`, 1 up | the provider: the metrics store bills by series | Runners past it share the label `_other` | `MAX_SERIES` = `4096` in `af_observability/src/runner/mod.rs` |
| TE02 | How often telemetry is sent | metrics every 60 s; traces every 5 s; logs every 1 s | ⚙️ daemon file, `[telemetry] metrics_export_interval_seconds`, `trace_export_interval_seconds` and `log_export_interval_seconds`, 1 up | the provider for metrics: it bills by samples a minute; nothing for the rest, the library's own defaults | A dashboard, a trace or a log is that late; more frequent sending costs more | `SPAN_SEND_EVERY` = `Duration::from_secs(5)`, `COLLECT_INTERVAL` = `Duration::from_secs(60)` in `af_otlp/src/pipelines/mod.rs` |
| TE03 | Time for one send | 10 s | ⚙️ daemon file, `[telemetry] export_timeout_seconds`, 1 up, then `OTEL_EXPORTER_OTLP_TIMEOUT` in ms | nothing; the library's own default | That batch is lost when the collector is slow | `DEFAULT_TIMEOUT` = `Duration::from_secs(10)` in `af_otlp/src/config/mod.rs` |
| TE04 | Traces and logs waiting to be sent | 2,048 of each, 512 in one send; one runner adds at most 128 trace entries a second | ⚙️ daemon file, `[telemetry] trace_queue_capacity` and `log_queue_capacity`, 1 up, `trace_batch_size` and `log_batch_size`, 1 to the queue; 🔒 for the 128 | the operating system: memory; the library's own defaults | Entries past the queue are dropped. Lower the batch if the collector refuses large ones | `log_queue_capacity` = `2048`, `log_batch_size` = `512` in `af_otlp/src/config/pipeline.rs`<br>`SPAN_QUEUE` = `2048`, `SPAN_BATCH` = `512` in `af_otlp/src/pipelines/mod.rs`<br>`RUNNER_SPANS_PER_SECOND` = `128` in `afr_telemetry/src/budget/mod.rs` |
| TE05 | Usage events from the app and the command line | the app holds 20 and sends traces within 10 s; the command line gives a send 1 s, waits 250 ms to spot an AI tool, and keeps trace files 7 days | 🔒 | nothing; nobody's work depends on it | An event is lost without a word | `DETECT_TIMEOUT_MS` = `250` in `cli/src/services/telemetry/ai-tool.layer.ts`<br>`POSTHOG_REQUEST_TIMEOUT_MS` = `1_000` in `cli/src/services/telemetry/analytics.layer.ts`<br>`RETENTION_DAYS` = `7` in `cli/src/services/telemetry/exporters/ndjson.ts`<br>`MAX_PENDING_EVENTS` = `20` in `app: lib/analytics/posthog.ts`<br>`EXPORT_TIMEOUT_MS` = `10_000` in `app: lib/telemetry/otlp.ts` |
| EX07 | Telemetry waiting for Grafana | 1,000 batches (`queue_size`), 8,192 items per batch (`send_batch_size`), checked every 1 s (`check_interval`); Fly sheds at 75 percent (`limit_percentage`) plus 15 percent spike (`spike_limit_percentage`); runner collector caps at 200 MiB (`limit_mib`) plus 50 MiB spike (`spike_limit_mib`) and retries 5 s (`initial_interval`) to 30 s (`max_interval`), given up after 300 s (`max_elapsed_time`) | 🔒 in the collector's file | nothing; the collector's own defaults and host memory | An outage longer than that loses telemetry | `queue_size`, `send_batch_size`, `check_interval`, `limit_percentage`, `spike_limit_percentage`, `limit_mib`, `spike_limit_mib`, `initial_interval`, `max_interval`, `max_elapsed_time`, `deploy/fly/otelcol-prod/config.yml`; `deploy/baremetal/otelcol-runner.yml` |

One run keeps its whole trace, however long it is.

Other settings:

| Setting in the daemon file | Default | Change it when… |
|---|---|---|
| `[telemetry] log_level` | `AGENTSFLEET_LOG_LEVEL` | You need more or less log detail |
| `[telemetry] posthog_host` | `POSTHOG_HOST` | Product analytics go to another host |
| `[telemetry] otlp_endpoint` | `OTEL_EXPORTER_OTLP_ENDPOINT` | The collector moves |
| `[telemetry] otlp_protocol` | `OTEL_EXPORTER_OTLP_PROTOCOL` | The collector speaks another protocol |

## App

Paths in this section start at `ui/packages/app/`.
The app keeps no clock on a request.
A send, a read or an upload ends when the server or the host ends it.

| Row | Limit | Value | Set with | What forces it | When you meet it | Source |
|---|---|---|---|---|---|---|
| AP01 | Request the app passes on for you | 12,599,296 bytes with text; 32 MiB with files | 🔒 | transport: the web framework cuts a longer body without a word, so both match DM03 | `413`, with the server's sentence | `TEXT_BODY_LIMIT_BYTES` = `12_599_296`, `CHAT_BODY_LIMIT_BYTES` = `32 * 1024 * 1024` in `app: lib/api/body-limits.ts` |
| AP02 | One live stream through the app's host | 240 s, then a new one | 🔒 | the provider: EX08 ends any reply at 300 s | Never; the stream renews itself, and a real break shows after 25 s | `STREAM_ROTATION_MS` = `240_000` in `app: lib/api/stream-lifetime.ts` |
| AP03 | Silence on a live stream | 45 s | 🔒 | transport: three missed keep-alives (DM06) | The app opens a new stream | `STREAM_SILENCE_TIMEOUT_MS` = `45_000` in `app: lib/streaming/stream-recovery-window.ts` |
| AP04 | How fast the app tries again | a stream: 1 s to 15 s apart five times, then every 30 s; a server may ask for 60 s; a failed page: at most 3, 6 and 12 s, then at most every 30 s; a finished reply: every 5 s, or 60 s after a refusal | 🔒 | nothing; it paces, and no try is the last | You read "offline" or a countdown while it goes on trying | `STEADY_RETRY_MS` = `30_000` in `app: app/(dashboard)/use-error-retry.ts`<br>`MAX_RETRY_AFTER_MS` = `60_000` in `app: lib/api/errors.ts`<br>`OFFLINE_RETRY_MS` = `30_000` in `app: lib/streaming/fleet-stream-reconnect.ts` |
| AP05 | Live stream of a chat you left | 30 s | 🔒 | DM02: it frees a stream another tab may need | The stream closes, and opens again when you return | `IDLE_RELEASE_MS` = `30_000` in `app: lib/streaming/fleet-stream-registry.ts` |
| AP06 | Time a non-error notice stays on the page | 8 s for info and success notices, held while hovered or focused; destructive error notices stay until dismissed | 🔒 | Indy, Dec 25, 2026 | Info and success notices dismiss after 8 s; destructive error notices stay readable until clicked away | `NOTICE_MS` = `8_000` in `app: components/layout/use-notice-timer.ts` |
| AP07 | What the browser remembers of a message you dismissed | 24 hours | 🔒 | the browser: its storage for a site is small | Never; unsent words stay until you send or dismiss them | `DISMISSAL_TTL_MS` = `HOURS_PER_DAY * MS_PER_HOUR` in `app: lib/streaming/pending-sends-storage.ts` |
| AP08 | Your open sessions in one page | 50 | 🔒 | the provider: its page of sessions | "Load more sessions" shows the rest; signing out the others reaches every one | `pageSchema` = `.max(50)` in `app: lib/auth/account-provider.ts`<br>`accountSessionPageSchema` = `.max(50)` in `app: lib/auth/account-types.ts` |
| AP09 | Wait for a new account to open after sign-up before showing slower-than-usual guidance | 90 s | 🔒 | the provider: the sign-up service sends its message again after 5 s and then after 5 minutes | The page says it is taking longer than usual, offers **Try again**, and keeps checking every 30 s in the background | `ACCOUNT_SETUP_GIVE_UP_MS` = `90_000` in `app: app/(entry)/AccountSetup.tsx` |
| EX08 | One reply from the app's host, streamed or not | 300 s; 800 s for a file download, the most our plan allows | 🌐 | the provider: Vercel | A live stream renews itself first (AP02). A download that needs longer breaks off, and you start it again | `maxDuration`, the two `download/route.ts` files; [Vercel's function limits](https://vercel.com/docs/functions/limitations) |
| EX09 | One request to the app's host | 4.5 MB | 🌐 | the provider: Vercel | `413` before AP01. Files go straight to the API, so only a very long text meets it | the same page |
| EX10 | A sign-in cookie | about 1 minute | 🌐 | the provider: Clerk's session token | Never; the app renews it every 45 s | `SESSION_REFRESH_INTERVAL_MS`, `lib/auth/client.ts` |

The app shortens what it shows and says so each time.
Tool output shows 3 lines, and 200 when opened; a call shows 120 characters; a table shows 25, 50 or 100 rows.
A message over 1,000 characters shows its first 600, and a chat opens with its newest 20 turns; one click shows the rest.

An account that is still opening after 90 s says that it takes longer than usual, offers **Try again**, and keeps polling every 30 s in the background (AP09).

## Command line

The command line keeps no clock on a request; the server or EX11 ends it.
Help and completions wait at most 10 s for your permissions, and then list every command.

| Row | Limit | Value | Set with | What forces it | When you meet it | Source |
|---|---|---|---|---|---|---|
| CL01 | Wait for the live reply to open before a message is sent | 10 s | 🔒 | Indy, Dec 25, 2026 | The message is sent all the same, and the saved reply prints at the end | `TAIL_OPEN_MAX_WAIT_MS` = `10_000` in `cli/src/commands/fleet/steer-turns.ts` |
| CL02 | Silence on a live reply | 45 s | 🔒 | transport: three missed keep-alives (DM06) | The command reads the saved turn every 1.5 s, for as long as it takes | `TAIL_SILENCE_TIMEOUT_MS` = `45_000` in `cli/src/commands/fleet/steer-turns.ts` |
| CL03 | Signing in | one request 15 s and a 1 MiB reply; the local page's connection 30 s | 🔒 | transport for the 15 s; nothing for the 1 MiB and the 30 s, which only guard a sign-in page | "retry `agentsfleet login`" | `IDLE_TIMEOUT_SECONDS` = `30` in `cli/src/commands/auth/login-callback.ts`<br>`OAUTH_REQUEST_TIMEOUT_MS` = `15_000`, `MAX_OAUTH_RESPONSE_BYTES` = `1024 * 1024` in `cli/src/commands/auth/login-oauth.ts` |
| CL04 | Wait for another command that is saving credentials | 30 s; dead holder process IDs are reclaimed immediately, and a lock older than 30 s is broken | 🔒 | the operating system: a command that was killed leaves its lock behind, and live refreshes may take up to CL03 (15 s) | "timed out waiting for credentials refresh lock" | `LOCK_TIMEOUT_MS` = `30_000`, `LOCK_STALE_MS` = `30_000` in `cli/src/lib/state-lock.ts` |
| CL05 | Longest wait the command line accepts from a 429 Retry-After header | 60 s | 🔒 | the API: a per-minute limit resets within 60 s (matches AP04) | A 429 asking for longer returns the refusal at once instead of waiting | `MAX_RETRY_AFTER_MS` = `60_000` in `cli/src/services/http-client.ts` |

Lists and logs shorten a reply to 80 characters and end it in an ellipsis; `--json` prints it whole.

## Deployment

| Row | Limit | Value | Set with | What forces it | When you meet it | Source |
|---|---|---|---|---|---|---|
| DP01 | Time a daemon gets to stop before its host kills it | 30 s | 🔒 in the deploy file | the provider: Fly gives 5 s when none is named and 300 s at most; Docker gives 10 s | A deploy cuts off requests that need longer (DM08) | `kill_timeout`, `deploy/fly/agentsfleetd-prod/fly.toml`; `stop_grace_period`, `deploy/self-host/compose.yaml` |
| DP02 | Health check of a machine | a daemon every 15 s, 5 s to answer, 30 s after start; the bus every 10 s, 2 s, 5 s; a collector every 15 s, 5 s, 20 s; self-hosted Postgres every 5 s, 5 s to answer, 20 retries | 🔒 in the deploy file | the provider: Fly's own way to find a dead machine; Docker Compose readiness for self-hosted Postgres | The host sends no requests to a machine that fails it | `interval`, `timeout`, `grace_period` and `retries` under a check, `deploy/fly/*/fly.toml`; `deploy/self-host/compose.yaml` |
| DP03 | Memory of one machine | a daemon 4 GB; the bus 512 MB; a Fly collector 512 MB; a runner collector 256 MB; the tunnel 256 MB | 🔒 in the deploy file | cost | A machine that runs out restarts; every request passes the tunnel, so its machine stops them all | `memory` under `[[vm]]`, `deploy/fly/*/fly.toml`; `MemoryMax`, `deploy/baremetal/otelcol-runner.service` |
| EX11 | First byte of a reply from the API | 125 s | 🌐 | the provider: Cloudflare's edge; only its Enterprise plan changes it | Error `524` | [Cloudflare's connection limits](https://developers.cloudflare.com/fundamentals/reference/connection-limits/) |
| EX12 | One request to the API | 100 MB on the Free and Pro plans, 200 MB on Business | 🌐 | the provider: Cloudflare's edge | `413`; our own 32 MiB (DM03) comes first | [Cloudflare's request limits](https://developers.cloudflare.com/workers/platform/limits/) |
| EX13 | Machines in production | 3 daemons, 2 for the bus, 2 collectors | 🔒 in the release workflow | cost; Indy, Nov 25, 2026, for the bus | With DM02, production holds 768 live streams | `.github/workflows/release.yml` |
| EX14 | Size of the tool image a sandbox mounts | 500 MB | 🔒 in the build | Indy, Dec 18, 2026 | The image build fails, never a run | `.github/actions/build-toolbox/action.yml` |
| EX15 | Connections of a self-hosted Postgres | the image's own default, 100 | 🌐 | Postgres | Four daemons with the default pool (DB01) use 80 | `deploy/self-host/compose.yaml` |

## Boot checks

For an invalid file, `agentsfleetd` reports `UZ-STARTUP-001` and names `AGENTSFLEET_CONFIG_FILE` before opening a socket.
`agentsfleet-runner run` prints the same code and exits before sending telemetry or connecting to the daemon.
For example, a file that holds the retired `[fleets]` section produces this error.

```text
agentsfleetd cannot boot: 1 environment fault
  AGENTSFLEET_CONFIG_FILE is set but unusable <varies>
```

Use positive counts, sizes and timeouts unless a row above allows `0`.

| Binary | Refused | Why |
|---|---|---|
| both | an unknown key or section, including the retired `[maintenance]`, `[inference]`, `[authoring.turn]`, `[fleets]`, `[fleet.durable_tasks]`, `[setup]`, `[context]` daemon sections and `[nats] default_wake_queue_size` | a typo must not pass as a default |
| both | a count, size or timeout of `0` | zero disables the limit it names |
| daemon | a default above its ceiling: page sizes, `min_connections` above `max_connections` | the default could never be served |
| daemon | a URL that is not absolute HTTP or HTTPS, or that embeds a user or password | credentials never ride a URL |
| daemon | `drain_timeout_seconds` under 6; `background_task_join_timeout_seconds` under 9 | shutdown needs time to finish in-flight work |
| daemon | `max_message_mib` over 32; `max_control_message_mib` over 2 | the runner message sizes (RN16) |
| daemon | `ttl_seconds` under 29, or an uncordon time outside the heartbeat and offline times | a runner's lifetime must outlast several heartbeats |
| daemon | a heartbeat above the least of 24 seconds, `ttl_seconds` − 28, `ttl_seconds` − 10 and half the offline time − 1 | each heartbeat must renew a runner before it stops its own sandboxes |
| daemon | `max_udp_payload_bytes` outside 1,200 to 65,507; a control buffer under 12 MiB; a data buffer under 64 MiB | the network path and the largest message |
| daemon | `[outbound.retries] initial_backoff_ms` above `max_backoff_ms` | the first wait cannot be longer than the longest |
| daemon | `installation_token_ttl_minutes` over 60 | GitHub's own ceiling |
| runner | `[egress] connect_timeout_seconds` above `request_timeout_seconds` | connecting is part of the request |
| runner | `default_shell_timeout_seconds` over 2,147,483 | the longest timer the runner can hold |
| runner | `max_shell_processes_per_run` of 8 or fewer | the 8 newest processes are never closed to make room |
| runner | `max_subagent_depth` over 2 or `[daemon] call_timeout_seconds` of 12 or less | subagents can nest only twice and the daemon needs time to answer |
| runner | `max_activity_batches_held` under 2 | one batch in flight and one queued |
| runner | `[guest] max_frame_mib` under 7, or at most four thirds of `[tools] max_file_read_mib` | a full directory listing, and one file read sent as base64, must fit |

## Precedence

The runner uses the value in its file or the default in code.
Most daemon settings follow the same rule.

If the **Default** or **Set with** column names an environment variable, the daemon checks its file first, then the variable, then the default in code.
See `config/values.rs` and `config/mod.rs` for the lookup order.

Database settings use a different order.
For example, `DATABASE_POOL_SIZE` overrides `[database]`, but `[database.api]` takes precedence for the API pool.
Check these sources in order and use the first value you find.

| Order | Source |
|---|---|
| 1 | `[database.api]` or `[database.migration]` |
| 2 | `DATABASE_POOL_SIZE`, `DATABASE_MIN_POOL_SIZE` and `DATABASE_ACQUIRE_TIMEOUT_MS`, in their `_API` or `_MIGRATOR` form |
| 3 | the same variables without a role suffix |
| 4 | `[database]` |
| 5 | the constant in code |

If you omit `min_connections` everywhere, the daemon keeps one quarter of the final pool size open, rounded down to at least one connection.

## Related pages

- [Scaling](./scaling.md): sizing replicas, Postgres and runners
- [Observability](./observability.md): the telemetry keys in use
- [Runner protocol](./runner_protocol.md): run deadline and heartbeat timing
- [Checkpoints](./checkpoints.md): how saves are made, kept and restored
- [The limits plan](../v2/reviews/limits-plan.md): the limits removed on Dec 25, 2026, and why
