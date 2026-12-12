---
type: explanation
audience: operator
verified: 2026-12-09
product_version: 0.99.0
executable: false
---

# Runner stream protocol

> Read this when a runner disconnects, loses a lease or receives a refusal from `agentsfleetd`.
> See [the index](./README.md) and [runner fleet](./runner_fleet.md).

## What it is

Each runner opens one outbound connection to `agentsfleetd`. It carries work, cancellation, lease renewals, progress and results for every run on that host.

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
| Runner | `AGENTSFLEET_API_URL` | Required base URL for the fenced HTTP run verbs; no default |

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
| `control` | Hello, credits, host-lease heartbeats (`Up::LeaseHeartbeat` / `Down::LeaseAck`), mid-run usage (`Up::UsageReport` / `Down::UsageAck`), inbox nudges (`Down::InboxReady`), saved-base nudges (`Down::BaseReady`), cancellation and drain |
| `work` | Runs (`Down::Run`), folded input, and a chat run's context load and save |
| `reports` | Run completion and its acknowledgement |
| `activity` | Live progress frames, with no acknowledgement |

Each message starts with a four-byte length in big-endian order, followed by UTF-8 JSON. The receiver rejects unknown fields, messages on the wrong stream and conflicting attempts to bind streams to a connection.

Control frames hold at most 2 MiB (`CONTROL_MESSAGE_BYTES_MAX`). Work, report and activity frames hold at most 32 MiB (`MESSAGE_BYTES_MAX`). At most 256 requests wait for answers at once.

Each stream kind draws on its own memory pool, split evenly between sending and receiving. Accepted runs keep a separate allowance of one full frame each, so busy workers cannot block report acknowledgements.

For [`UZ-RUN-032`](../../rustd/crates/daemon/afd_gateway/src/connection/unframed.rs), check the size of the assignment. If the run exceeds the frame limit, the daemon fails the turn with `frame_too_large` before sending it.

### Opening and protocol version

The runner sends `Hello` with its active attempts and free worker count. During a brief reconnect, it includes the prior `connection_id`.

The daemon proposes a connection identifier in `Prepared`. The runner replies with `Confirm`.
Once the daemon records ownership, `Welcome` carries the confirmed `connection_id`, `lease_expires_at`, heartbeat interval and frame limits.

For `UZ-RUN-023`, compare `af_wire::protocol::VERSION` on the runner and daemon. Both must use `agentsfleet.runner.v11`. The daemon rejects any other version at `Hello`, before assigning work.

### Host-connection lease and streaming usage

A lease gives the runner temporary control of every active attempt on its connection. If several attempts expire together, check the last heartbeat for that connection.
The runner sends `Up::LeaseHeartbeat` with its `connection_id`, `host_facts`, `active_attempts`, `parked` sandboxes and `closing` flag.

The daemon extends `runner.connections.lease_expires_at` in one write. Renewal leaves `exec.attempts` and `exec.lanes` unchanged.
The `Down::LeaseAck` reply carries the new deadline, current policy and `cancel_attempts` list.

After a model call, the runner sends `Up::UsageReport` with the `attempt_id`, `fencing_token`, `seq` and unacknowledged usage `lines`.
The daemon replies with `Down::UsageAck`. Its `recorded_through` field identifies the last request the daemon has saved.

When a new message reaches an active lane's `exec.inbox`, the daemon sends `Down::InboxReady` with the `lane_id`.
The runner can include that input at its next safe stopping point.

When a task saves a repository base, the daemon sends `Down::BaseReady` to runners with active tasks in that workspace.
A runner waiting for that base can [retry its save plan](checkpoints.md) immediately.

| Timing | Value | Meaning |
|---|---|---|
| Host heartbeat cadence | 15 seconds by default (`[runner.health] heartbeat_interval_seconds`) | Sends `Up::LeaseHeartbeat` renewing the single `runner.connections` lease; each answer has a 5-second deadline |
| Host lease Time-to-Live (TTL) | 45 seconds by default (`[runner.run] ttl_seconds`) | Covers heartbeat cadence (15 s), answer (5 s), reconnect budget (7 s), and renewal slack (`15 s < 45 s - 9 s`) |
| Self-fence margin | 9 seconds (`LEASE_SELF_FENCE_MARGIN`) | The runner begins shutdown of local sandboxes at `lease_expires_at - 9 s` if renewal fails |
| Silence | Two heartbeat intervals (30 s) | Closes the connection |
| Offline | 135 seconds (3 × `ttl_seconds`) | Three host leases of silence; the host reads `offline` |
| Reconnect budget | 7 seconds (`STREAM_RECOVERY_BUDGET`) | HTTP/3 setup 2 seconds, HTTP/2 setup 2 seconds, opening and rebuild 3 seconds |
| Reconnect delay | Jittered exponential backoff, capped at 30 seconds | The first answered request resets it |

[Runner timing](../../rustd/crates/daemon/afd_runner/src/timing/mod.rs) and [shared timing constants](../../rustd/crates/foundation/af_core/src/timing/mod.rs) check these relationships at compile time.

The daemon [reserves credit](./billing.md) in advance through `reserved_nanos` and per-attempt holds.
If a usage report exhausts the available credit, the daemon sends `Down::Cancel`.

If a host stops responding, `TimerDispatcher` marks its active attempts as expired in `exec.attempts` at the lease deadline. It charges for runtime through that deadline and sets `billed_at`.

For affected lanes with waiting work, `TimerDispatcher` sets `ready_at` and wakes the scheduler. Check `agentsfleet_connection_reaps_total` to count expired connections.

### Reconnect, ownership and drain

If the connection drops, the runner has seven seconds (`STREAM_RECOVERY_BUDGET`) to reconnect with its existing `connection_id`.
When the daemon accepts that identifier, the active attempts keep their `active_conn_id` and continue.

A clean restart omits `connection_id`.
When a new connection replaces the old one, the daemon expires the previous connection's attempts and closes its socket with `UZ-RUN-021`.

When you archive or delete a fleet, the daemon saves the cancellation before sending `Down::Cancel`. If the runner misses that message, it receives the decision in `Down::LeaseAck.cancel_attempts` or on reconnect.

Revoking or rotating a token blocks new grants immediately, even if the old socket remains open.

During a daemon drain, the daemon stops assigning runs and answers accepted requests. It then sends `go_away` and closes. The runner reconnects with its `connection_id` and pending results still in memory.

### Results and acknowledgements

If a worker stays busy after a run ends, check whether the daemon acknowledged the result. A worker retries the report from memory with the original identifiers until the daemon acknowledges it or rejects it permanently.

Postgres stores results, acknowledgements and billing records. Retrying after a lost acknowledgement adds no second charge.

At shutdown, the runner allows 35 seconds for accepted work and result delivery. Workers have five more seconds to clean up before the runner cancels them.

### Run payload and fenced verbs

Every `Down::Run` carries one turn of a fleet's thread. Its payload holds the fleet's name, unfinished tasks, memory window, thread history and network policy.

When `inputs_waiting` is true, the runner checks for later messages to include before its first model call. A false value lets it skip that request.

The assignment includes image attachments in `event.request_json`. History keeps each turn's `actor`, `event_type` and optional `images`. The runner keeps each image with its original message.

Before calling an image-capable provider, the runner scales down any image wider or taller than 2,048 pixels. The runner makes every model call.

A fencing token identifies the current assignment. The runner uses it to read and save [compacted chat context](context_lifecycle.md) on the work stream.

Some [API operations](api_resources.md) still use HTTP under `/v1/runners/me/runs/{run_id}`. The daemon checks the run's token for access requests, trigger changes, task bindings and full tool records.

A run sends one `POST /searches` or `POST /extracts` under that same run URL for each web tool call. Both carry `fencing_token` and `call_number`. Only a public fleet may use them.

The daemon allows 12 seconds across all attempts. Before contacting a vendor, it reserves a call in `thread.run_web_calls` for that run, call number, vendor and operation. A search that falls back from Parallel to Exa reserves a call for each.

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
| [UZ-RUN-023](https://docs.agentsfleet.net/api-reference/error-codes#UZ-RUN-023) | Runner and daemon speak different protocol versions | Deploy the runner and daemon from one release |
| [UZ-RUN-024](https://docs.agentsfleet.net/api-reference/error-codes#UZ-RUN-024) | The stream ended or stopped answering | None; the runner reconnects. If it repeats, check UDP and TCP reach to the stream URL |
| [UZ-RUN-032](https://docs.agentsfleet.net/api-reference/error-codes#UZ-RUN-032) | A run's payload exceeds the frame | The daemon fails the turn at assignment without retrying |
| [UZ-RUN-035](https://docs.agentsfleet.net/api-reference/error-codes#UZ-RUN-035) | An operator cordoned or drained the runner | The runner keeps reconnecting. An operator can [lift the cordon or drain](runner_fleet.md#runner-state). |

For repeated disconnects, check `agentsfleet_runner_stream_connect_total` and the fallback counter in [observability](observability.md). Logs omit tokens, private keys, payloads and tenant text.

## Limits

- The runner keeps pending reports only in memory. If the process dies, it can lose the report and any usage the daemon hasn't saved.
- If the outage lasts beyond the reconnect budget, the runner stops its sandboxes before the confirmed lease expires. Another runner can then take eligible work.
- A [cordon or drain](runner_fleet.md#limits) blocks authentication, including lease renewals.
- Repository tests cover the protocol. After deployment, the development runner checks the Fly route through private DNS, both transports and a recent heartbeat.

## Related pages

- [Generate and store listener certificates](../../playbooks/operations/runner_stream_tls/001_playbook.md)
- [Runner fleet](runner_fleet.md): registration, policy, state and failure recovery
- [Runner runtime](runner_execution.md): what the runner does with a run
- [Configuration reference](config_reference.md): every daemon and runner key
- [Authentication rules](../AUTH.md)
