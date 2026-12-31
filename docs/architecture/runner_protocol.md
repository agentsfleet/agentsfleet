---
type: explanation
audience: operator
verified: 2026-12-29
executable: false
---

# Runner stream protocol

[Deploy the daemon and runners from the same release](releases.md#verify-a-paired-rollout).
The [handshake](#opening-handshake) authenticates the runner and establishes which connection owns its work.

## What it is

Each `agentsfleet-runner` opens one outbound connection to `agentsfleetd`.
Four streams carry work, cancellation, host heartbeats, progress and results for every run on that host.

The runner tries HTTP/3 first and can retry over HTTP/2 after a network failure. Only the runner opens connections, so it needs no inbound listener.

```text
agentsfleet-runner ── private network ──> agentsfleetd stream listener
                      HTTP/3 over UDP port 4443
                      HTTP/2 over TCP port 4443
```

User Datagram Protocol (UDP) carries HTTP/3 through the QUIC transport. Transmission Control Protocol (TCP) carries HTTP/2.

## Why it exists

The daemon sends work when a runner has a free worker. Idle workers never poll for work. All workers share one authenticated connection.

The runner authenticates with its runner token. Only the daemon needs datastore credentials, because [runners](runner_fleet.md) reach Postgres through the daemon.

## How it behaves

### Settings and certificates

| Process | Setting | Effect and default |
|---|---|---|
| Daemon | `AGENTSFLEET_RUNNER_STREAM_LISTEN_ADDR` | TCP and UDP bind address; default `[::]:4443` |
| Daemon | `AGENTSFLEET_RUNNER_STREAM_TLS_CERT_FILE` | Required Privacy-Enhanced Mail (PEM) leaf certificate followed by its issuer chain; no default |
| Daemon | `AGENTSFLEET_RUNNER_STREAM_TLS_KEY_FILE` | Required PEM private key for that leaf; no default |
| Runner | `AGENTSFLEET_RUNNER_STREAM_URL` | Required HTTPS origin with no credentials, path, query or fragment; no default |
| Runner | `AGENTSFLEET_RUNNER_STREAM_TLS_CA_CERT_FILE` | Optional issuer bundle added to operating-system trust; default operating-system trust |
| Runner | `AGENTSFLEET_RUNNER_TOKEN` | Required `agt_r` runner token; no default |
| Runner | `AGENTSFLEET_API_URL` | Required base URL for HTTP requests that must prove the runner still owns the run. No default. |

If the connection fails before authentication, check `AGENTSFLEET_RUNNER_STREAM_URL` first. In development, set it to `https://agentsfleetd-dev.internal:4443`. The client adds `/v1/runners/me/stream`.

Check the certificate against the hostname in the stream URL. If the operating system doesn't trust the certificate authority (CA), provide the issuer's public certificate. The runner authenticates with a bearer token and needs no client certificate.

The installer puts the trust bundle at `/etc/agentsfleet/runner-stream-trust.pem`. Follow the [certificate playbook](../../playbooks/operations/runner_stream_tls/001_playbook.md) to generate and store certificates in the vault.

See the [configuration reference](config_reference.md) for `[runner.listener]` and stream memory limits. To trace startup errors, check [daemon preflight](../../rustd/crates/daemon/main/src/preflight/runner_listener/mod.rs) and [runner configuration](../../rustd/crates/runner/afr_supervisor/src/config/stream.rs).

### Transports and fallback

Both transports require Transport Layer Security (TLS) 1.3 with `X25519MLKEM768` hybrid key exchange. Both reject peers that support only classical key exchange.

The runner can retry network failures and transport timeouts over HTTP/2. A certificate, credential, protocol or policy error stops the attempt. An explicit HTTP `CONNECT` proxy selects HTTP/2 directly.

If HTTP/3 fails and HTTP/2 connects, the runner skips HTTP/3 for new connections for 30 seconds. An existing HTTP/2 connection stays on HTTP/2 even after that interval.

Each QUIC datagram carries at most 1,232 bytes of payload by default. That fits the 1,280-byte minimum Internet Protocol version 6 (IPv6) maximum transmission unit (MTU) after headers.

Set `[runner.listener] max_udp_payload_bytes` to change the [datagram limit](../../rustd/crates/protocol/af_stream/src/mtu.rs). The peer's advertised limit still applies.

Allow UDP and TCP on the stream port so HTTP/2 can take over if UDP fails. Any proxy between the runner and daemon must stream data in both directions at once.

A tenant runner needs the stream URL, the trust file and a route to the daemon. In development, check the `wg-quick@fly-dev` WireGuard tunnel to Fly. Split Domain Name System (DNS) settings route `*.internal` lookups through that tunnel.

### Four streams on one connection

The runner authenticates once on the control stream. It attaches three more streams to that connection. Each uses `POST /v1/runners/me/stream` to exchange data in both directions.

| Stream | Carries |
|---|---|
| `control` | Hello, credits, host heartbeats (`Up::Heartbeat` / `Down::HeartbeatAck`), mid-run usage (`Up::UsageReport` / `Down::UsageAck`), inbox nudges (`Down::InboxReady`), saved-base nudges (`Down::BaseReady`), cancellation and drain |
| `work` | Runs (`Down::Run`), folded input, and a chat run's context load and save |
| `reports` | Run completion and its acknowledgement |
| `activity` | Live progress frames, with no acknowledgement |

Each message starts with a four-byte length in big-endian order, followed by UTF-8 JSON. The receiver rejects unknown fields, messages on the wrong stream and conflicting attempts to bind streams to a connection.

Control frames hold at most 2 MiB (`CONTROL_MESSAGE_BYTES_MAX`). Work, report and activity frames hold at most 32 MiB (`MESSAGE_BYTES_MAX`). At most 256 requests wait for answers at once.

Each stream kind draws on its own memory pool, split evenly between sending and receiving. Accepted runs keep a separate allowance of one full frame each, so busy workers cannot block report acknowledgements.

For [`UZ-RUN-032`](../../rustd/crates/daemon/afd_gateway/src/connection/unframed.rs), check the size of the assignment. If the run exceeds the frame limit, the daemon fails the turn with `frame_too_large` before sending it.

### Opening handshake

The runner opens the control stream with its bearer token and `agentsfleet-runner-kind: control`.
The `Hello` frame lists the attempts the runner still holds. It starts with zero credits.

The daemon proposes a connection identifier in `Prepared`, and the runner replies with `Confirm`.
Once the daemon records ownership, `Welcome` carries the confirmed `connection_id`, initial `heartbeat_expires_at`, heartbeat interval and frame limits.
The runner receives host policy in `Down::Policy` and heartbeat replies.

Work, reports and progress each open on that same connection. Each stream sends its kind and the confirmed connection ID without a bearer token.

The [gateway](../../rustd/crates/daemon/afd_gateway/src/stream_headers.rs) rejects missing or repeated stream kinds before assigning work.
The [runner](../../rustd/crates/runner/afr_supervisor/src/downlink/connect.rs) rejects a reply that arrives out of order or names the wrong connection.

### Host-connection heartbeat and streaming usage

One `Up::Heartbeat` covers all active attempts on a host.
The runner sends its connection ID, host facts, active attempts, parked sandboxes and shutdown status.
The daemon extends `runner.connections.heartbeat_expires_at` once per connection, without updating individual runs or threads.

`Down::HeartbeatAck` returns the new deadline, current policy and attempts to cancel.
Check `cancel_attempts` after a stop request, a task deadline or a depleted balance.

The runner reports model usage separately.
After each model call, `Up::UsageReport` identifies the attempt, fencing token and highest sequence number in the batch.
The `recorded_through` field in the `Down::UsageAck` response tells the runner which requests the daemon has saved.

When a new message arrives in `loops.active_turns` for an active thread, the daemon pushes `Down::InboxReady { lane_id }`. The runner folds that input at its next safe boundary.

When a task saves a repository base, the daemon pushes `Down::BaseReady` to runners with live task runs in that workspace. Waiting captures then plan again immediately ([checkpoints](checkpoints.md)).

| Timing | Value | Meaning |
|---|---|---|
| Host heartbeat cadence | 15 seconds by default (`[runner.health] heartbeat_interval_seconds`) | Sends `Up::Heartbeat` renewing the single `runner.connections` heartbeat; each answer has a 5-second deadline |
| Host heartbeat Time-to-Live (TTL) | 45 seconds by default (`[runner.run] ttl_seconds`) | Covers heartbeat cadence (15 s), answer (5 s), reconnect budget (7 s), and renewal slack (`15 s < 45 s - 9 s`) |
| Self-fence margin | 9 seconds (`HEARTBEAT_SELF_FENCE_MARGIN`) | At `heartbeat_expires_at - 9 s`, the runner starts shutting down local sandboxes. |
| Silence | Two heartbeat intervals (30 s) | Closes the connection |
| Offline | 135 seconds (3 × `ttl_seconds`) | Three host-heartbeat TTL windows of silence; the host reads `offline` |
| Reconnect budget | 7 seconds (`STREAM_RECOVERY_BUDGET`) | HTTP/3 setup 2 seconds, HTTP/2 setup 2 seconds, opening and rebuild 3 seconds |
| Reconnect delay | Jittered exponential backoff, capped at 30 seconds | The first answered request resets it |

[Runner timing](../../rustd/crates/daemon/afd_runner/src/timing/mod.rs) and [shared timing constants](../../rustd/crates/foundation/af_core/src/timing/mod.rs) check these relationships at compile time.

For a platform key, the daemon [checks available credit](billing.md#how-a-run-is-charged) before starting the run.
A self-managed key skips that check.
If a usage report leaves too little credit for a platform run, the daemon sends `Down::Cancel`.

The self-fence margin leaves time for sandbox cleanup before another host can take over.

If a host dies, `TimerDispatcher` expires the active runs on that connection.
It records runtime charges, sets `ready_at` on the affected threads and wakes the scheduler.
Check `agentsfleet_connection_reaps_total` for these recoveries.

### Reconnect, ownership and drain

After a short outage, the runner sends its existing connection ID in both the `agentsfleet-runner-connection` header and the `Hello` frame.
If it reconnects within the [7-second recovery budget](#host-connection-heartbeat-and-streaming-usage), the daemon reuses the connection record.

The runner lists attempts claimed by workers in `Hello.running` and discards queued frames from the closed stream.
The daemon preserves listed attempts and releases older assignments missing from that list before sending new work.

A streamed lane starts in `assigning`. The gateway changes it to `running` after reserving a writer slot and just before handing over the frame.
If rendering fails or a daemon recovers an `assigning` lane, it requeues the turn without charging runtime or consuming a retry.

After handoff the runner may have started work.
Reconciliation settles missing attempts at the earlier of the confirmed reconnect time and the durable task’s execution deadline.
The next assignment takes a new fence.

Reusing a connection advances the host placement revision. A clean restart changes the connection ID.
Each stream tracks its own committed assignments so a superseded stream cannot claim work under its replacement’s revision.

The [reconciliation query](../../rustd/crates/daemon/afd_runner/src/connections/reap_superseded.sql) matches the confirmed connection, runner and heartbeat deadline.
A repeated handshake cannot settle the same attempt twice. Ordinary heartbeats do not expire an attempt because it was absent from a snapshot.

A clean restart omits `connection_id`.
The daemon expires the previous connection's attempts and closes its socket with `UZ-RUN-021`.

Both [expiry](../../rustd/crates/daemon/afd_runner/src/connections/reap_expired.sql) and [restart](../../rustd/crates/daemon/afd_runner/src/connections/reap_superseded.sql) find threads through two links.
A thread can still point to the old connection, or an active run on that connection can name the thread.
The daemon locks those threads in order and releases only those the old connection still owns.

If another worker takes over during cleanup, the new run keeps its thread.
The daemon meters the old run up to the earlier of heartbeat expiry and connection closure.
Repeating cleanup leaves the wallet balance unchanged.

Archive and delete save the cancellation before sending it. `Down::HeartbeatAck.cancel_attempts` and reconnect carry that saved decision if an immediate `Down::Cancel` frame is lost. Revoking or rotating a token fences new grants before the old socket notices.

During a daemon drain, the daemon stops assigning runs and answers accepted requests. It then sends `go_away` and closes. The runner reconnects with its `connection_id` and pending results still in memory.

### Results and acknowledgements

If a worker stays busy after a run ends, check whether the daemon acknowledged the result. A worker retries the report from memory with the original identifiers until the daemon acknowledges it or rejects it permanently.

Postgres stores results, acknowledgements and billing records. Retrying after a lost acknowledgement adds no second charge.

On normal shutdown, the runner allows [255 seconds](../../rustd/crates/runner/afr_supervisor/src/shutdown.rs) to finish accepted work and deliver results.
It then signals workers to stop and allows [five seconds](../../rustd/crates/runner/afr_tools/src/lib.rs) for cleanup before aborting any remaining workers.

### Run payload and fenced verbs

Every `Down::Run` carries one turn of a fleet's thread. Its payload holds the fleet's name, unfinished tasks, memory window, thread history and network policy.

When `inputs_waiting` is true, the runner checks for later messages to include before its first model call. A false value lets it skip that request.

The runner finds new files in `RunPayload.uploads` and earlier files in each history turn's `Turn.uploads`.
Each entry includes `id`, `name`, `media_type`, `size_bytes` and `sha256`.
The optional signed HTTPS download `url` lasts 75 minutes, covering the 15-minute restore window plus one hour (`FS11`, `FS12`).

If signing fails, the daemon omits `url` and still sends the assignment.

The runner downloads each missing file under the 20 MiB ceiling and checks its exact byte length and Secure Hash Algorithm 256-bit (SHA-256) digest.
It skips files already present in the sandbox at matching size and writes missing files to `/workspace/.agentsfleet/uploads/<upload_id>/<name>`.
Guest workspace walks, packing and checkpoint scans exclude `.agentsfleet/uploads/`.

For the current turn, the runner attaches `Part::Media` only for kinds in the selected model's `inputs` alongside a path line.
Pictures wider or taller than 2,048 pixels are scaled down, while earlier turns carry path lines alone.
The runner makes every model call.

A fencing token identifies the current assignment. The runner uses it to read and save [compacted chat context](context_lifecycle.md) on the work stream.

For [HTTP calls](api_resources.md) under `/v1/runners/me/runs/{run_id}`, the daemon checks the run's fencing token.
These calls include access requests, trigger changes, task bindings and tool records.

To contact another fleet in the same workspace, the runner sends [`POST /steers`](../../rustd/crates/protocol/af_wire/src/steer_verb/mod.rs) under that run URL.
The request requires `fencing_token`, `fleet_id`, `text` and `intent`.
Valid intents are `request`, `question`, `result`, `blocker` and `acknowledgment`.

Check `disposition` in the HTTP 202 response to see whether the recipient has work.

| Disposition | Effect |
|---|---|
| `admitted` | `turn_id` identifies the recipient's turn. If `replayed` is true, the daemon returned an existing turn. |
| `acknowledged` | The sender confirmed receipt. The daemon sent nothing to the recipient. |
| `unchanged` | The daemon recognized a repeated exchange and skipped delivery. |

Only `admitted` includes `turn_id` and `replayed`.

A completed chat reports [generated files](../designs/workspace-file-delivery.md) by slot, producing call, reference, size and SHA-256.
After settlement, the runner uses `POST /artifacts` under the same run URL to probe, append or interrupt a transfer.

A newline ends the JSON header with the fencing token, slot and action. An append carries a byte offset and up to one mebibyte of raw bytes. The response gives the durable offset and state.

A retry sends the original snapshot. A refusal leaves the text reply intact.

A run sends one `POST /searches` or `POST /extracts` under that same run URL for each web tool call. Both carry `fencing_token` and `call_number`. Only a public fleet may use them.

The daemon has a 12-second budget across all attempts. Before each provider request, the daemon saves the run, call, provider and operation in `loops.run_web_calls`. A search that falls back from Parallel to Exa reserves each call separately.

If the response goes missing, the runner cannot tell whether the call succeeded and skips the retry. A crash after reservation can count a call the daemon never sent. Reservations limit attempts and add no customer charge.

The daemon saves each answer under the call's effect key. If a replacement run repeats the same request for that turn, the daemon returns the saved answer without contacting the vendor.

After an HTTP `502` or `503` extraction failure, check for both `UZ-WEB-009` and `local_read_permitted: true`. Only that combination allows one local read without credentials. The runner uses the remaining tool time and checks network policy at each redirect.

### Refusals

| Code | Cause | Next action |
|---|---|---|
| [UZ-RUN-001](https://docs.agentsfleet.net/api-reference/error-codes#UZ-RUN-001) | Missing, changed or invalid runner token | Set the runner's current token; re-register if needed |
| [UZ-RUN-009](https://docs.agentsfleet.net/api-reference/error-codes#UZ-RUN-009) | An operator revoked or deleted the runner | Register the host again to return it to service |
| [UZ-RUN-021](https://docs.agentsfleet.net/api-reference/error-codes#UZ-RUN-021) | A newer connection owns the runner | Stop the duplicate process; run one process per token |
| [UZ-RUN-022](https://docs.agentsfleet.net/api-reference/error-codes#UZ-RUN-022) | The fleet was archived or deleted | Stop the run and report its final result |
| [UZ-RUN-023](https://docs.agentsfleet.net/api-reference/error-codes#UZ-RUN-023) | The runner rejected a stream message or the transport rejected the TLS key exchange | Check the failing frame or the negotiated key exchange, then confirm both binaries came from the same release |
| [UZ-RUN-024](https://docs.agentsfleet.net/api-reference/error-codes#UZ-RUN-024) | The stream ended or stopped answering | None; the runner reconnects. If it repeats, check UDP and TCP reach to the stream URL |
| [UZ-RUN-032](https://docs.agentsfleet.net/api-reference/error-codes#UZ-RUN-032) | A run's payload exceeds the frame | The daemon fails the turn at assignment without retrying |
| [UZ-RUN-035](https://docs.agentsfleet.net/api-reference/error-codes#UZ-RUN-035) | An operator cordoned or drained the runner | The runner keeps reconnecting. An operator can [lift the cordon or drain](runner_fleet.md#runner-state). |

For repeated disconnects, check `agentsfleet_runner_stream_connect_total` and the fallback counter in [observability](observability.md). Logs omit tokens, private keys, payloads and tenant text.

## Limits

- The runner keeps pending reports only in memory. If the process dies, it can lose the report and any usage the daemon hasn't saved.
- If the outage lasts beyond the reconnect budget, the runner stops its sandboxes before `heartbeat_expires_at`. Another runner can then take eligible work.
- A [cordon or drain](runner_fleet.md#limits) blocks new connections and host heartbeats.
- Repository tests cover the protocol. After deployment, the development runner checks the Fly route through private DNS, both transports and a recent heartbeat.

## Related pages

- [Generate and store listener certificates](../../playbooks/operations/runner_stream_tls/001_playbook.md)
- [Runner fleet](runner_fleet.md): registration, policy, state and failure recovery
- [Runner runtime](runner_execution.md): what the runner does with a run
- [Configuration reference](config_reference.md): every daemon and runner key
- [Authentication rules](../AUTH.md)
