---
type: explanation
audience: contributor
verified: 2026-11-27
executable: false
---

# Rust ownership: which crate owns which mechanism

A push times out. The retry library can tell you when to try again. Which part of the code can tell you whether GitHub already accepted the commit?

This page separates what a library handles from decisions your code still needs to make.
See the [Rust standard](../../.orly/standards/languages/rust.md) for the project rules.

## What it is

If you’re building an agent, start with the [Guffbolt guide](../../rustd/guffbolt/GUIDE.md).
To change how the runner uses a model or tool, find the owner of that step below.

| Behavior | Crate or module | What the caller decides |
|---|---|---|
| Model requests and responses | [`guffbolt-ai`](../../rustd/guffbolt-ai/README.md) | Which provider and model to use, and how to supply credentials |
| Conversation and tool calls | [`guffbolt`](../../rustd/guffbolt/README.md) | Which tools to allow, what to save and when to ask a person |
| JSON Web Token (JWT) signatures | `jsonwebtoken`, `RS256` and `EdDSA` (`Ed25519`) | time, expiry, issuer, audience, subject, scope, key-bound algorithm match, and workspace checks in `afd_identity` |
| JSON Web Key (JWK) parsing | `jsonwebtoken::jwk::Jwk` | refusing keys other than RSA (`RS256`) and Ed25519 (`EdDSA`), mismatched `use`, `alg` or `key_ops`, and ambiguous key identifiers |
| Key set freshness | `afd_identity::jwks::cache` | 6-hour freshness, 30-second refresh throttle, 15 minutes of outage grace |
| Caches | `moka` | How long a cached value stays valid and when to discard it |
| Retries | `backon` schedules the next attempt | Each caller decides whether another attempt is safe |
| Secret text | `af_crypto::secret::SecretString`, over `zeroize` | explicit exposure and redacted formatting |
| Secret JSON | `af_crypto`'s `SecretObject` and `SecretBytes`; `serde` parses | guarding keys and string values, refresh tokens included |
| Encrypted rows | `afd_vault::StoredEnvelope`, via SQLx `FromRow` | workspace additional authenticated data, always required |
| Migrations | SQLx `Migrator`, with checksums | `afd_db`'s bounded advisory lock |
| URL escapes | `percent-encoding` | refusing malformed escapes; form `+` handling |
| Calendar dates | `jiff` | how out-of-range times display |
| Identifiers | `uuid` through `af_core::id::Uuid7`; randomness from `Entropy::uuid_randomness` | each caller's error type and clock |
| Environment settings | `af_core::env::optional`: trimmed, blank as unset | the runner's untrimmed token reader, which refuses a padded token |
| HTTP clients that ignore a proxy | `afd_identity::direct(timeout)` | redirect bounds, set by each caller |
| Hex and entity tags | `hex::encode`; `af_core::lower_hex`; `af_core::etag::compute` | constant-time tag comparison in `af_crypto` |
| A coded failure's log fields | `Coded::logged()` and `Coded::told()` in `af_core` | which code a line names |
| Egress slots | `afr_firewall`'s `Kernel::slots()` | one pool per running kernel; a fake per test |
| Sandbox engines | `afr_engine`'s `Engine`, `Sandbox` and `Parked` traits | one `afr_engine_*` crate per engine; only the runner binary and `af_e2e` name one |
| Egress plan read-back | `afr_engine::enforce`, retried through `backon` | each engine's `EgressEnforcer` and the stale-plan refusal |
| Trees into and out of a sandbox | `af_guest_wire::tree`, over `tar` and `cap-std` | Both the host and the guest check that files stay within the allowed directory |
| Toolbox and workspace images | `afr_image` | When to verify, prepare, mount, reuse and release an image |
| Cgroup limits | `afr_cgroup` | the memory each engine adds to its guest's: the monitor's overhead and the write cache |
| Cgroup v2 file names and the freezer | `af_cgroup` | which files the host's run cgroups and the guest's tenant leaf write; only the guest agent freezes, and only its tenant leaf |
| The guest agent's link | `af_guest_wire`'s messages, framing and refusals; `afr_guest_client` on the host, `afg_agent` in the guest | no other crate speaks the link, and neither end links the other's crate |
| The inner environment | `afg_entry`'s `confine` module, over `rustix` | the namespaces a tenant process runs in, its entry as the guest user, and the renewal a restore starts from |
| Available memory | `procfs-core`'s `Meminfo` | the overcommit ratio and the per-microVM reservation |
| Path-segment and `LIKE` escaping | `af_validate::rules`; `afd_db` | nothing |
| Approval status words | `afd_api_wire::approval` | nothing |
| `If-None-Match` | `headers::IfNoneMatch`, through `precondition_passes` | the task read and the model list |
| Datastore clients | `sqlx`, `async-nats` | every statement and authorization rule |
| Svix webhook signatures | `af_webhook::vendor::svix`, a vendored copy with its compatibility tests | which route accepts the scheme |

## Why it exists

Two copies of a check can drift apart. Reuse the existing implementation when you add a new caller.
Search the workspace and maintained crates before writing a limiter, retry, cache, parser, pool or protocol.

## How it behaves

Consider a timeout while a durable task sends a commit to GitHub. GitHub may already have updated the branch.
[`afd_fleet` checks the branch history](../../rustd/crates/daemon/afd_fleet/src/durable_task/github/publish.rs) for a matching commit before allowing another write.

If someone rewrote the branch history, the commit could be missing even after a successful write.
The task keeps the outcome [unknown](durable_tasks.md#publishing-to-a-pull-request) until it can confirm what happened.

When replacing a library, check that the replacement still rejects every input the current implementation refuses.
The table records earlier decisions and the behavior a replacement must preserve.

| Proposed replacement | Why it was refused |
|---|---|
| `url::Url` for the connector token pin, the vault projection guard and the runner allowlist | WHATWG URL parsing reads `\` as `/`, collapses `///`, accepts `scheme:host` and empty userinfo; each hand guard refuses these |
| `backon` for regenerating a name on collision | not a retry: no transient fault and no wait, just a new draw inside one held connection |
| `headers::IfMatch` for write preconditions | `*` and tag lists would pass where these routes answer 412, and a malformed member would be skipped instead of refused |
| `garde` or `af_validate::Limit` for a raw body cap or a clamping `?limit` | a byte cap is checked before parsing, with its own code; `Limit` refuses where these routes clamp |
| `oauth2` for `afd_connector`'s exchange | the shared part is one five-field form; provider policy would still need its adapters |

Secret wrappers protect the memory they own.
They cannot erase copies in parser buffers, error paths, borrowed input or transport libraries.

## Limits

- Before adding a new crate, search the workspace’s `Cargo.toml` and the source tree for an existing implementation.
- If a replacement now rejects every invalid input in the table, bring the tests that demonstrate it.

## Related pages

- [`docs/RUST_ERROR_STANDARD.md`](../RUST_ERROR_STANDARD.md): how errors are declared
- [Rust standard](../../.orly/standards/languages/rust.md)
- [Postgres schemas](./postgres_schemas.md): migrations and layout
- [Testing](./testing.md)
