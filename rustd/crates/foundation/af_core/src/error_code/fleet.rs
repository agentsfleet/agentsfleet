//! The codes the fleet plane answers with — a runner's, and a fleet's own.
//!
//! `UZ-RUN-*` is the runner-to-control-plane wire, where the stock runner
//! classifies a refusal by BOTH status and code, so several entries here carry
//! a note about which status is load-bearing. `UZ-AGT-*` is the fleet itself —
//! its create, its access and its triggers; `UZ-FLEET-*` is its lifecycle. `UZ-MEM-*` is its memory,
//! and `UZ-API-001` is the shed that happens before any of it.

use super::ErrorCode;

/// No `runner.runners` row matches the presented runner token.
///
/// `ERR_RUN_INVALID_RUNNER_TOKEN`. The runner plane's [`AUTH_UNAUTHORIZED`]:
/// a separate code because the runner client classifies its own plane's
/// rejections, and a tenant-plane 401 reaching it would be a category error.
pub const RUN_INVALID_RUNNER_TOKEN: ErrorCode = ErrorCode::declare("UZ-RUN-001");

/// A report arrived from a holder the fleet has already superseded.
///
/// A 409, and the conflict is literal: two runners each believe they hold one
/// fleet, and the fence says which of them is right. The refused report writes
/// NOTHING — the flip, the settle and the tally all ride one guarded statement,
/// so a stale writer cannot land a partial finalize on the current holder's
/// run.
pub const RUN_STALE_FENCING_TOKEN: ErrorCode = ErrorCode::declare("UZ-RUN-005");

/// No run with that id belongs to the presenting runner.
///
/// One code for two facts, deliberately: a run that never existed and a run
/// belonging to ANOTHER runner both answer this. The load is scoped by
/// `runner_id`, so a runner asking about a peer's run gets the same 404 a
/// missing row gets — the scope IS the ownership check, and distinguishing the
/// two would turn this endpoint into an oracle for which run ids are live.
pub const RUN_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-RUN-006");

/// The runner is known and its administrative state bars the runner plane.
///
/// `ERR_RUN_ADMIN_STATE_BLOCKED`. Revoke and delete land here, terminally: the
/// runner stops. A cordon or drain is [`RUN_ADMIN_PAUSED`] instead.
pub const RUN_ADMIN_STATE_BLOCKED: ErrorCode = ErrorCode::declare("UZ-RUN-009");

/// The run moved to another runner before this renewal.
///
/// Reached when the fence no longer holds or the row is no longer `active`, and
/// also when the run row advanced but the thread did not — a
/// half-applied renewal is reported LOST rather than renewed, because the thread
/// can be reassigned before the deadline the reply would name.
pub const RUN_LOST: ErrorCode = ErrorCode::declare("UZ-RUN-011");

/// The tenant's credit pool cannot fund another slice of this run.
///
/// A 402, and the status is load-bearing: the runner classifies a renew
/// refusal by status AND code. The payer's balance is the only ceiling a run
/// has, so an operator tops it up and the next run proceeds.
pub const RUN_RENEWAL_NO_CREDITS: ErrorCode = ErrorCode::declare("UZ-RUN-012");

/// No runner row matches an operator-supplied runner id.
///
/// Unlike [`RUN_INVALID_RUNNER_TOKEN`], the caller has already authenticated on
/// the operator plane, so naming the missing resource is safe and actionable.
pub const RUNNER_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-RUN-014");

/// A runner still in service cannot have its record retired.
///
/// The destructive step is the revoke; deleting merely retires a row the revoke
/// already made inert, so a delete that arrives first is refused rather than
/// escalated.
pub const RUNNER_MUST_REVOKE_FIRST: ErrorCode = ErrorCode::declare("UZ-RUN-016");

/// An operator asked a revoked runner to self-test.
///
/// Revocation is terminal and the runner will never heartbeat to collect the
/// request, so this is a conflict rather than a malformed action.
pub const RUN_SELFTEST_REFUSED: ErrorCode = ErrorCode::declare("UZ-RUN-018");

/// The event a run is answering came from nowhere a message can go.
///
/// A 409: an API steer, a webhook or a schedule fire records no thread, so a
/// line said before the answer has no place to land. The runner's `message`
/// tool hands the code to the model, which says it in the report instead.
pub const MESSAGE_NO_CHANNEL: ErrorCode = ErrorCode::declare("UZ-RUN-019");

/// A newer connection owns this runner; the superseded process must halt.
pub const RUN_STREAM_SUPERSEDED: ErrorCode = ErrorCode::declare("UZ-RUN-021");

/// An operator durably cancelled this run.
pub const RUN_CANCELLED: ErrorCode = ErrorCode::declare("UZ-RUN-022");

/// The runner rejected a stream message or the transport refused the TLS key exchange.
pub const RUN_PROTOCOL_UNSUPPORTED: ErrorCode = ErrorCode::declare("UZ-RUN-023");

/// The runner's stream ended or stopped answering; the runner reconnects on its own.
pub const RUN_STREAM_DISCONNECTED: ErrorCode = ErrorCode::declare("UZ-RUN-024");

/// A platform caller asked to mint a tenant runner's token.
///
/// A new token would hand the platform a working credential for a host its
/// tenant holds; the tenant rotates its own runners.
pub const RUNNER_TENANT_MANAGED: ErrorCode = ErrorCode::declare("UZ-RUN-026");

/// Issue refused a placement the assignment should already have filtered.
///
/// Log-only: a foreign tenant's runner, or a tenant runner assigned work that
/// would carry a platform model key. Any occurrence means the assignment has a hole.
pub const RUNNER_PLACEMENT_REFUSED: ErrorCode = ErrorCode::declare("UZ-RUN-027");

/// Present recovery state cannot run under the replacement's current setup.
pub const RUN_CHECKPOINT_INCOMPATIBLE: ErrorCode = ErrorCode::declare("UZ-RUN-028");

/// The expected recovery head or an immutable retry identity changed.
pub const RUN_CHECKPOINT_CONFLICT: ErrorCode = ErrorCode::declare("UZ-RUN-029");

/// Recovery storage cannot currently provide the exact committed generation.
pub const RUN_CHECKPOINT_UNAVAILABLE: ErrorCode = ErrorCode::declare("UZ-RUN-030");

/// A checkpoint exceeds a declared state, manifest, transfer or custody bound.
pub const RUN_CHECKPOINT_LIMIT: ErrorCode = ErrorCode::declare("UZ-RUN-031");

/// The deployment configures no checkpoint storage, so a workspace save cannot
/// begin. Not retryable: only an operator setting `[checkpoint.storage]` helps.
pub const RUN_CHECKPOINT_UNCONFIGURED: ErrorCode = ErrorCode::declare("UZ-RUN-034");

/// An operator cordoned or drained this runner. Retryable: the runner keeps
/// its process, takes no runs, and reconnects at its backoff until an operator
/// runs `uncordon` or `undrain` (`M261_001` §7).
pub const RUN_ADMIN_PAUSED: ErrorCode = ErrorCode::declare("UZ-RUN-035");

/// A run's assignment would not fit the runner protocol's frame
/// (`af_wire::protocol::MESSAGE_BYTES_MAX`), so its turn fails at assignment
/// instead of lapsing on a runner that never received it.
pub const RUN_FRAME_TOO_LARGE: ErrorCode = ErrorCode::declare("UZ-RUN-032");

/// A tenant or the platform registered a host it already registered.
///
/// A host registers once per owner: `(tenant_id, host_id)` is unique on the
/// runner row, nulls not distinct. The refusal names the runner, and its owner
/// recovers it by rotating its token rather than minting a second runner for
/// one machine.
pub const RUNNER_HOST_REGISTERED: ErrorCode = ErrorCode::declare("UZ-RUN-033");

/// A fleet declared a credential the vault does not hold.
///
/// `ERR_AGENTSFLEET_CREDENTIAL_MISSING`. Reached from the run path, where it
/// is LOGGED rather than answered: a fleet that names a credential nobody
/// stored cannot run, so the event is ended with a terminal row and the asking
/// runner is told there is no work. The code is what an operator correlates the
/// blocked event with.
pub const AGENTSFLEET_CREDENTIAL_MISSING: ErrorCode = ErrorCode::declare("UZ-AGT-003");

/// This workspace already holds a fleet under the requested name.
///
/// Only ever answered for a name the CALLER chose. A create that names nothing
/// takes `fleet-` and the last twelve hex digits of its own id, a value no
/// caller typed and no other fleet holds.
pub const AGENTSFLEET_NAME_EXISTS: ErrorCode = ErrorCode::declare("UZ-AGT-006");

/// A fleet's authored configuration is not one this daemon can store.
///
/// `UZ-AGT-007` stays unassigned; its case answers
/// [`VAULT_DATA_TOO_LARGE`](crate::error_code::VAULT_DATA_TOO_LARGE).
///
/// One code for every way a fleet's setup configuration can be unusable — a
/// field of the wrong type, an unknown key, a gate condition that parses to
/// nothing. `af_fleet_runtime` tells those apart internally and this does not,
/// deliberately: the caller's remedy is the same for all of them, which is to
/// look at the document, and the distinction is in the log beside the request
/// id where an operator can read it.
pub const AGENTSFLEET_INVALID_CONFIG: ErrorCode = ErrorCode::declare("UZ-AGT-008");

/// No fleet with that id lives in this workspace.
///
/// A 404 that deliberately collapses two cases: an id naming nothing, and an id
/// naming a fleet another workspace owns. Every statement on this surface is
/// workspace-scoped in its predicate, so the daemon does not learn which of the
/// two it was and could not disclose it if asked. Distinct from the ownership
/// layer's 403, which is about the WORKSPACE in the path — see
/// [`AUTH_FORBIDDEN`]; the two axes are separate and both are checked.
pub const AGENTSFLEET_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-AGT-009");

/// The fleet will not take new work, so a steer was refused rather than taken.
///
/// A 409 carrying `current_state`, and the status is the whole point: a
/// message accepted for a fleet that is not active would be a 202 whose run
/// never happens, and a person watching for their answer would wait forever.
/// The caller reads the archived state without re-reading the fleet.
pub const AGENTSFLEET_NOT_ACTIVE: ErrorCode = ErrorCode::declare("UZ-AGT-012");

/// No event under that identifier, in that fleet, in that workspace.
///
/// One code for three facts — no such event, an event of another fleet, an
/// event of another workspace — because the statement carries the scope as a
/// predicate and hands back one empty result for all three. A code that told
/// them apart would be disclosing across a tenant boundary what a caller is not
/// entitled to ask.
pub const TURN_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-AGT-015");

/// A steer's `operation_id` names a message this fleet already admitted with
/// different text, or by another sender.
///
/// A 409 carrying `current_state: "admitted"`. The id is the caller's name for
/// ONE message, repeated only on its retries, so the same id with another body
/// is a client that reused it — and answering the first message's event would
/// tell that client its second message was delivered when it never ran.
pub const AGENTSFLEET_OPERATION_CONFLICT: ErrorCode = ErrorCode::declare("UZ-AGT-016");

/// No kept record for that tool call, on that event, in that fleet and
/// workspace.
///
/// The sibling of [`TURN_NOT_FOUND`], and one code for the same reasons: an
/// unknown call, a call id that is not one, a call whose full output was never
/// posted, and a call of another workspace's fleet all answer alike, because
/// the statement carries the scope as a predicate. Telling them apart would
/// disclose across a tenant boundary.
pub const TOOL_CALL_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-AGT-017");

/// The fleet is archived, so no lifecycle change applies to it.
///
/// A 409 with `current_state: "archived"`, not the 404 of a fleet that is not
/// there: an archived fleet still reads, so answering "not found" to its edit
/// while its read succeeds would tell a client two different things about one
/// row. Archive is terminal, so the client's next step is delete or a new
/// fleet, never a retry.
pub const AGENTSFLEET_ARCHIVED: ErrorCode = ErrorCode::declare("UZ-AGT-020");

/// Stop named a turn that already finished: answered, failed, or recorded.
///
/// A 409 carrying `current_state`, the turn's stored status, so a client tells
/// "the answer won the race" from "this turn never ran" without re-reading it.
/// The answer stands: Stop never rewrites a settled turn. A turn already
/// cancelled is not this refusal; Stop answers it 200, because a retried Stop
/// must see the state it asked for.
pub const TURN_FINISHED: ErrorCode = ErrorCode::declare("UZ-AGT-021");

/// A run asked for a secret or an integration the workspace does not hold.
///
/// A 404: the name is not in the workspace vault and no connected integration
/// answers to it, so there is nothing a person could approve. The fleet's
/// `request_access` tool reads it back as a refusal and the run continues.
pub const FLEET_ACCESS_NAME_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-AGT-022");

/// A run asked for an integration, or added a trigger, for a provider the
/// workspace has not connected.
///
/// A 409: the name is real, and connecting the provider in the workspace is
/// what resolves it, so a retry after that succeeds.
pub const FLEET_PROVIDER_NOT_CONNECTED: ErrorCode = ErrorCode::declare("UZ-AGT-023");

/// The fleet already holds a trigger of this kind on this source.
///
/// A 409: one webhook per source, one GitHub App subscription and one Slack
/// channel per fleet, which `fleet.triggers`' unique key holds. The fleet
/// removes the old one first, or keeps it.
pub const FLEET_TRIGGER_EXISTS: ErrorCode = ErrorCode::declare("UZ-AGT-024");

/// A webhook trigger names a signing secret the workspace vault does not hold.
///
/// A 404: a trigger whose deliveries could never be verified would hand out
/// a URL every delivery to fails, so the add is refused until the secret is
/// stored.
pub const FLEET_TRIGGER_SECRET_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-AGT-025");

/// Upload storage is unconfigured or unreachable, so file attachments cannot be accepted (503).
pub const UPLOAD_STORAGE_UNAVAILABLE: ErrorCode = ErrorCode::declare("UZ-AGT-028");

/// A fleet create targeted the deployment's system workspace (403).
///
/// The workspace named by `PLATFORM_ADMIN_WORKSPACE_ID` holds platform keys
/// only and never runs fleets. `UZ-AGT-028` is reserved for another fleet
/// refusal in the same family.
pub const FLEET_SYSTEM_WORKSPACE: ErrorCode = ErrorCode::declare("UZ-AGT-029");

/// Two checkout repositories configured on the same fleet resolve to the same
/// checkout folder basename, so cloning both into `/workspace` would collide.
pub const FLEET_REPOSITORY_CONFLICT: ErrorCode = ErrorCode::declare("UZ-AGT-034");

/// A fleet asked to steer itself.
///
/// A 409 with `current_state: "self"`: the sender is the target, so the work
/// would wake the run that sent it. The fleet answers the person instead, or
/// steers another fleet.
pub const FLEET_STEER_SELF: ErrorCode = ErrorCode::declare("UZ-AGT-018");

/// The fleet a memory request names is not one this workspace holds.
///
/// A 404 collapsing the same two cases [`AGENTSFLEET_NOT_FOUND`] collapses, for
/// the same reason: an id naming nothing and an id naming another workspace's
/// fleet are one answer, and telling them apart would make the endpoint an
/// oracle. It is a SEPARATE code because the memory surface resolves the fleet
/// under the api role BEFORE it may touch the `memory` schema at all — a caller
/// who fails this never reaches the role switch, so `UZ-MEM-002` says no memory
/// statement ran, where `UZ-AGT-009` is answered by one that did.
pub const MEM_AGENTSFLEET_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-MEM-002");

/// The durable memory store would not answer.
///
/// A 503 where a refused statement elsewhere answers
/// [`INTERNAL_DB_QUERY`](crate::error_code::INTERNAL_DB_QUERY), and the
/// difference is what the caller is being told. Memory is the one datastore
/// this product degrades around — a fleet whose durable memory is unreachable
/// still runs, on ephemeral workspace memory — so the code says this SURFACE is
/// down rather than that the request was bad. The role switch shares it with
/// the reads: a connection that cannot become `memory_runtime` is a memory
/// backend that will not serve, whatever the reason underneath.
pub const MEM_UNAVAILABLE: ErrorCode = ErrorCode::declare("UZ-MEM-003");

/// The fleet is holding nothing under the key a forget named.
///
/// A 404 rather than a silent 204, and that is the whole of why the code
/// exists: an operator removing a lesson the fleet learned wrong has to find
/// out they mistyped the key, because the alternative is believing the entry is
/// gone while the next load seeds it into another run.
pub const MEM_ENTRY_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-MEM-004");

/// The instance is already serving as many requests as it admits.
///
/// `ERR_API_BACKPRESSURE`. A 429, and the one refusal in this registry that is
/// raised BEFORE anything about the caller is known — no credential has been
/// read, no handler has run. It says nothing about the request because at the
/// moment it is written nothing about the request has been looked at; what it
/// carries instead is `Retry-After`, which is the only actionable fact there is.
pub const API_BACKPRESSURE: ErrorCode = ErrorCode::declare("UZ-API-001");

/// This instance is already carrying as many event streams as it will hold.
///
/// `ERR_SSE_STREAM_CAP`. A 503 where its neighbour is a 429, and the split is
/// the point: backpressure counts requests IN FLIGHT and means "you are asking
/// too fast", while a stream is in flight for minutes and this means "this
/// instance cannot hold another one". Counting them on one ceiling would let a
/// wall of dashboards close the API, so streams are capped on their own and
/// shed with their own code — a client that sees this reopens the STREAM later
/// rather than slowing every request down.
pub const SSE_STREAM_CAP: ErrorCode = ErrorCode::declare("UZ-API-002");
