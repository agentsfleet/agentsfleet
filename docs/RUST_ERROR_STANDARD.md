# Rust error standard

Mandatory for every crate under `rustd/`. A new crate follows this on its first
commit; an existing one is not exempt because it predates the rule.

The rules themselves, their examples and the divergence from
`M-ERRORS-CANONICAL-STRUCTS` are ERR-RS, RS-FROM, RS-MAPERR and RS-SOURCE in
[the Rust standard](../.orly/standards/languages/rust.md). **This file is the local
override:** it records what `rustd/` generates instead of hand-writing, and
which crates take the hull and which do not. It also names where a crate is
deliberately off the rule.

## The four rules, and how this repository meets them

The standard above carries the rules. This section shows only the local shape, because the portable rule and the reference
guideline both describe something this repository does not hand-write.

> [!IMPORTANT]
> **`af_core::error_shell!` is the implementation. Do not hand-write the error
> type**. A hand-rolled `struct Error` in a new crate is a defect, even though
> both upstream texts describe one.

`M-ERRORS-CANONICAL-STRUCTS` prescribes a situation-specific `struct` carrying
a `Backtrace`. The Rust standard (RS-FROM) prescribes a `#[from]`-composed flat
enum behind one alias. Under `rustd/` a crate writes neither by hand.

A crate declares a private `ErrorKind` and calls `error_shell!` for the boxed
`struct Error`. That type carries a captured backtrace, a `[CODE] message`
`Display` and a self-skipping `source()`. `error_lifts!` generates the
per-source `From` impls.

| # | Rule | Met here by | Decided by |
|---|---|---|---|
| 1 | One error type per crate, one `Result` alias beside it | `error_shell!` for the type; the alias is **hand-written**, always | reviewer (ERR-RS) |
| 2 | Compose with `From`; `?` does the lifting | `error_lifts!`, or a hand-written `From` where a crate composes only a few sources | reviewer |
| 3 | `map_err` only to ADD context the call site alone knows | unchanged — no macro involved | reviewer (RS-MAPERR), which catches a `map_err` that stringifies its own cause |
| 4 | `source()` returns what caused you, never yourself | `error_shell!` generates the self-skipping `source()` | reviewer |

**The alias is the one part that stays hand-written**, in every crate, including
those calling the macro. An alias that only appears after macro expansion is one
a reader cannot see, which is the thing rule 1 exists to prevent.

**Not every crate takes the hull**, and the test is a property of the error
rather than a list of names. See §"The shared hull" below for which crates are
on each side and why a fieldless refusal vocabulary stays a plain enum.

**One deliberate exception, and it is security not style**. `af_crypto`'s
`ErrorKind::OpenFailed` declines to wrap the Authenticated Encryption with
Associated Data (AEAD) library's reason. A wrong key, a tampered tag and
mismatched associated data all answer `UZ-INTERNAL-003`.

Telling a caller which one it was would hand it a decryption oracle.

## What changed under this standard (M176)

| Measure | Before | After |
|---|---|---|
| Crates with a `Result` alias | 0 | 5 |
| Explicit `Result<T, Error>` spellings | 55 | 0 |
| `From` / `#[from]` conversions | 2 | 7 |
| `map_err` in `agentsfleetd` | 5 | 0 |
| `map_err` elsewhere | 54 | 54 — all context-adding, correct |
| Crates whose `source()` returned themselves | 4 | 0 |

`af_core`, `af_crypto`, `afd_db`, `afd_auth` gained the alias.
`af_core`, `af_crypto`, `afd_db` had `source()` corrected.

The corrected chain, from a real boot against a stopped Postgres:

```text
BEFORE                              AFTER
✗ cannot boot: <one string>         ✗ cannot boot: the API database
                                      would not answer
(chain ends — to_string() ate it)     caused by: [UZ-INTERNAL-001] the api
                                        datastore is unreachable
                                        caused by: error communicating with
                                          database: Connection refused
                                          caused by: Connection refused
                                            (os error 61)
```

## The shared hull: `error_shell!` and `error_lifts!`

Rules 1, 2 and 4 describe scaffolding that every crate-level error repeats:

- the boxed `struct Error` with its captured backtrace
- the `From<ErrorKind>` that is the one place a kind becomes an error
- the `Display` rendering `[CODE] message`
- the `source()` that skips the kind

None of it depends on what went wrong, so `af_core::error_shell!` generates it.
`af_core::error_lifts!` generates the per-source `From` impls rule 2 asks for.

**Applies wherever a crate's error COMPOSES a source or CARRIES data**. That is
the test, and it is a property of the error rather than a list of crate names.
The previous wording named crates, which let a crate keep a plain enum by being
on the list rather than earning it.

If any kind holds a `#[source]`, a `#[from]`, or a bound field, the crate calls
both macros. The hull exists to stop nine crates hand-writing the same boxed
struct, captured backtrace, `[CODE]` `Display` and self-skipping `source()`. An
error with a cause or a payload has all four to share.

**A fieldless refusal vocabulary keeps its plain enum**, and this is a
performance rule, not an exemption. `afd_auth::Error` is seven fieldless
variants (`Copy`, `const fn code()`, `const fn detail()`, `pub const ALL`).
`afd_http`'s guard returns it on every request that fails to authenticate.

It has no source to skip and no backtrace to box. The hull would add a heap
allocation and a `Backtrace::capture()` to the hottest refusal path in the
product, and buy nothing. It would also cost the exhaustive `ALL` walk that pins
each client-visible detail string byte-for-byte
(`rustd/crates/daemon/afd_auth/tests/auth_error_taxonomy.rs`).

`afd_sse::Error` is the same shape for the same reason. A crate on THIS side of
the line must say which property put it there, in its own module note. Being a
plain enum today is not the argument.

**`afd_state` inherits rather than declares.** It implements `afd_auth`'s
`CredentialDirectory` and `CapabilitySource`, whose signatures mandate
`Unavailable`, so it owns no error to give a hull to. A crate implementing a
foreign trait does not choose the trait's error type.

**A finer-grained type still lifts**. The carve-out below lets a crate keep a
second type where a caller DISCRIMINATES on it.

That type still composes into the crate's `Error`, through `error_lifts!` or a hand-written `From`.
A caller that only propagates keeps writing `Result<T>`.

## Conformance, crate by crate

Every crate under `rustd/` appears below. The `Hull` column applies the
property test above crate by crate rather than keeping a second list in sync.
No row is open, and `agentsfleetd`'s two types stay off the hull for the
property their row names.

| Crate | Owns an `Error` | Hull | Notes |
|---|---|---|---|
| `af_core` | ✅ | `error_shell!` + `error_lifts!` | `struct Error` + private `ErrorKind`, per M-ERRORS-CANONICAL-STRUCTS. Also DECLARES both macros |
| `af_config` | ✅ | `error_shell!` | Generic loading faults carry the file path with typed I/O, TOML and garde sources. Contextual errors are raised where their path and field are known. The daemon maps their safe display into its startup refusal. |
| `af_crypto`, `afd_bus`, `afd_mail`, `afd_tenant` | ✅ | `error_shell!` + `error_lifts!` | same shape; each foreign source lifts through the macro |
| `afd_db` | ✅ | `error_shell!` | same shape; composes no foreign error through `From` |
| `afd_fleet` | ✅ | `error_shell!` + `error_lifts!` | same shape; its sources lift through the macro in `error/lift.rs` |
| `afd_admin`, `afd_turns`, `afd_approval`, `afd_billing`, `afd_connector`, `afd_credential`, `afd_cron`, `afd_turns`, `afd_fleet_ops`, `af_fleet_runtime`, `afd_gate`, `afd_identity`, `afd_ingress`, `afd_library`, `af_observability`, `afd_outbound`, `afd_runner`, `afd_vault` | ✅ | `error_shell!` + `error_lifts!` | same shape: private `ErrorKind`, a `code()` naming an existing registry code, and raiser functions beside it. Most also keep raisers in `error/raise.rs`, an `answer()` table pairing each kind with its code and sentence, and a `one_of_each_kind()` sample behind `test-util`; not every crate has all three |
| `af_context` | ✅ | `error_shell!` + `error_lifts!` | Hand-written `Result` alias, private `ErrorKind`, typed JSON and adapter causes, and the existing internal-operation code. |
| `afd_fleet_lifecycle` | ✅ | `error_shell!` + `error_lifts!` | Private kinds preserve typed causes, and one `answer()` table pairs each with its code and sentence. The HTTP adapter retains entity tags and current state, while logging safe code/detail only (`afd_http/src/handler/fleet_refusal.rs`). |
| `afd_memory` | ✅ | `error_shell!` + `error_lifts!` | composes `afd_db`, `sqlx`, `af_crypto` and `af_core` errors and carries a context, a detail and a store name, so it takes the hull |
| `af_otlp` | ✅ | `error_shell!` + `error_lifts!` | composes the exporter's build errors. Its second type, `Refused` (a knob and the sentence it accepts), is DISCRIMINATED on: the daemon's preflight reports each refused knob beside every other fault, so it needs the knob as data, and `Refused` lifts into `Error` as the `Knob` kind |
| `af_observability` (second type) | ✅ | via the crate hull | `ParsePolicy` is the `FromStr::Err` a trait mandates for `Policy`; no fallible function answers with it, and serde flattens it at its one call site. It carries the number parser's error as a `#[source]` rather than a string |
| `afr_agent`, `af_guest_wire`, `afr_engine`, `afr_cgroup`, `af_cgroup`, `afr_firewall`, `afr_image`, `afg_entry`, `afr_supervisor`, `af_secrets`, `af_providers`, `afr_telemetry` | ✅ | `error_shell!` + `error_lifts!` | the Rust runner's and the guest agent's crates (`af_guest_wire`'s one error is raised by both ends of the agent's link; the guest crates' errors never cross to the host and lift no seam error): private `ErrorKind`, `code()` answering with EXISTING registry codes — a runner failure is read by an operator on the host's journal, never by a client, so it mints no `UZ-RUN-*` code that `public/openapi.json` would publish; the log line's `event` says which failure it was |
| `afg_entry` (second type) | ✅ | via the crate hull | `confine::Error` is the inner environment's own failure, raised where a tenant process's namespaces are built, entered or renewed; the entry's `Error` lifts it as its `Confine` kind |
| `afr_engine` (the seam), `afr_engine_firecracker` | ✅ | via the seam's hull | an engine answers the seam's `afr_engine::Error`. A building block's or an engine's own failure crosses it whole through `afr_engine::EngineFailure`: `Error::engine` keeps its code, sentence and causes, and the seam refusal it carries (`is_ambiguous`, `missing_mechanism`, `egress_refusal`) still reads through it (`afr_engine/src/error/fault.rs`). Each building block lifts the seam's error as a `transparent` `Seam` kind. The engine crate calls `error_shell!` alone for what only it raises: Firecracker's unusable KVM device, held workspace image, reached memory bound, silent monitor and exhausted jail users |
| `af_egress` | ✅ | `error_shell!` + `error_lifts!` | a refused request carries its host, method or credential name, so it takes the hull. Every refusal goes back to the model as an error: the model reads `detail()`, never the `[CODE]` rendering, and a tool picks the model's code from `refusal()`, a fieldless `Copy` `Refusal` it discriminates on (`afr_tools/src/egress/mod.rs`). A mint the daemon refused keeps the daemon's code |
| `afr_memory` | ✅ | `error_shell!` + `error_lifts!` | composes garde's report and the secret matcher's build error; each source arises at one call site, so each lift carries one meaning |
| `afr_tools` | ✅ | `error_shell!` | no kind wraps a cause, so nothing lifts. `ToolErrorCode` and `Unanswered` are fieldless `Copy` enums the agent loop DISCRIMINATES on to choose what the model is told, and stay plain |
| `af_egress` (second type) | ✅ | via the crate hull | `BlockedAddress` is found by walking a resolver's error chain, where the guard that refused a private address is the only thing that knows it did; reqwest owns the error between them, so it cannot compose by `From` |
| `afd_auth` | ✅ | none, by design | seven FIELDLESS variants — `Copy`, `const fn code()`, `const fn detail()`, `pub const ALL` — returned per request by `afd_http`'s guard. Nothing to box and no `source()` to skip; see the hull section above |
| `afd_sse` | ✅ | none, by design | one fieldless variant, same reasoning |
| `af_validate` | ❌ by design | n/a | owns no error: a garde rule answers with garde's own error, and `Limit::parse` with `LimitBreak`, a fieldless `Copy` refusal whose two variants the routes map to their two sentences |
| `guffbolt` | ✅ one per surface | none, by design | a standalone published crate that depends on no `af_*` crate, so it cannot call `error_shell!`. It still meets ERR-RS: one hand-written type per unrelated surface, each holding its typed cause and each with its `Result` alias beside it: `McpError` (an MCP server's connection and calls, `tools/mcp`), `EnvError` (a tool environment's resolve and start, `tools/env/error.rs`), `BuildError` (a run's tools not built: `MissingBackend`, a tool named without its backend, or a name two added tools share, `tools/builder`) and `InvalidPattern` (a tools configuration pattern, `tools/builder/config.rs`). A failed model call is the embedder's own type (`Ending<F>`, `Conversation::Failure`); `Chat`'s is `ChatFailure<E>`, the model's own `E` or a silent first step, which no function returns as a `Result`, so it has no alias |
| `guffbolt-ai` | ✅ one, by hand | none, by design | a standalone published crate that depends on no `af_*` crate, so it cannot call `error_shell!`. Behind feature `wire` it writes one `Error` by hand, with its `Result` alias beside it (`guffbolt-ai/src/error/`). `Error` boxes a private `ErrorKind` with typed `thiserror` sources, and its `source()` skips the box. It carries no registry code: `af_providers` maps it to one, asking `is_reply_too_large`, `is_refused`, `is_unsendable` and `is_invalid_request`. An embedder's transport answers `SendError`, whose `Refused`, `Unanswered` and `Failed` each hold a cause; the wire keeps it in `Error`'s source chain (`wire/transport/mod.rs`) |
| `agentsfleet_runner` | ❌ by design | n/a | the terminal binary: every failure ends at `OrExit::or_exit` or `io_failed`, which logs it under `run_failed` with its registry code and turns it into an `ExitCode`. Nothing receives its failures, so its signatures are `Result<T, ExitCode>` and it has no `Result` alias |
| `afg_agent` | ❌ by design | inherits `af_guest_wire::Error` | guest server library whose operations cross the vsock link; returns `af_guest_wire::Error` directly rather than wrapping a second guest-only hull |
| `afd_state` | ❌ by design | n/a | re-exports `afd_auth::error::Unavailable`, the error its foreign traits mandate (see §"The shared hull"); its `Result` alias defaults to it and `src/error.rs` says why |
| `agentsfleetd` | two, by necessity | none, by design | `BootFailure` and `MigrateFailure`, both in `src/error.rs` beside the preflight `Fault` and `Refusal` that lift into `BootFailure` — see below for why they cannot merge. Both compose `afd_db::Error`, which the property test would put on the hull, and the property that keeps them off it is that their `Display` IS the output: `fatal` prints it as the boot sentence and walks `source()` beneath it, and `serve` sends it as the analytics event's `reason` beside the `error_code` field. The hull's `[CODE]` prefix would repeat that code in both, and its captured backtrace would print a second, unfiltered time beside `fatal`'s own frames and reach the analytics sink under `RUST_BACKTRACE` |
| `afd_api_wire` | n/a | n/a | no fallible function: request and response shapes, refused by garde on the type |
| `afd_identity` (second type) | ✅ | via the crate hull | `BlankSecret` folded into `Error`; `ClaimUnavailable` and `MetadataUnwritten` kept as their own `Copy` types because callers DISCRIMINATE on them, and composed by `error_lifts!` |
| `afd_api` | n/a | n/a | it assembles the router and server from the plane crates. A handler's failure is a `Refusal`, as in the crates below, and a tool call that forms no request is answered with a sentence for the model that made it (`src/mcp/call`). `openapi::mcp_tools::render` returns the generator's own error to the command that prints it |
| `afd_http`, `afd_api_tenant`, `afd_api_ingress`, `afd_api_operator`, `afd_api_runner` | ❌ by design | n/a | a handler's failure is an HTTP response. Handlers answer `Result<Response, Refusal>`, where `afd_http`'s `Refusal` boxes the rendered `Response` (`afd_http/src/handler/refusal/mod.rs`); request parsers answer a fieldless refusal such as `BrokenEscape` or a static sentence the handler renders |
| `af_wire` | ❌ by design | n/a | `TraceRejection` and `DetailRejection` are fieldless `Copy` refusals naming the bound a tool trace or tool record broke; the daemon logs the reason and drops the item (`afd_fleet/src/run/tool_detail/mod.rs`). `FailureClass` is the `failure_reason` field on the wire `ReportRequest`, not a Rust error |
| `af_webhook` | ❌ by design | n/a | a delivery that fails to verify is a `Verdict`, and its fieldless `Refusal` names one of the three documented reasons; nothing on this side failed, so it is not an error (`af_webhook/src/verdict.rs`) |

### Where rule 1 is deliberately not met, and why

**`agentsfleetd` has two error types.** They cannot be merged. Both compose
`afd_db::Error` by `#[from]` (boot's when the API pool will not open, migrate's
when the schema will not apply).

One enum cannot carry two variants deriving `From<afd_db::Error>`, because that
is two `From` impls for one pair of types. Collapsing them into a single variant
would be worse than the duplication. "The API database would not answer" and
"the schema was not applied" are different incidents with different fixes.

`serve` and `migrate` are different processes that never run at once. The crate
therefore carries no `Result` alias either, since it would have to default to
one of the two. A reader seeing the short spelling would have to check which,
and rule 1 exists to prevent exactly that.

**A crate may keep a second, finer-grained type where a caller
DISCRIMINATES on it**. `afd_auth::VerifyError` is finer than what a client is
told, on purpose. `afd_identity::ClaimUnavailable::UnknownSubject` is
deliberately not an outage, and the caller matches on it and answers with the
empty capability set.

Both compose into their crate's `Error` by `From`, so a caller that only
propagates still writes `Result<T>`. A type that nothing discriminates on has
not earned this. `afd_identity`'s `BlankSecret` was a unit struct exactly one
function returned and nothing matched on, and it is a variant of `Error` now.
