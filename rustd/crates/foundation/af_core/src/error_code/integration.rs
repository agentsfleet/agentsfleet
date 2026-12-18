//! The codes that answer for a third party this daemon reaches on a fleet's
//! behalf — the credential it brokers, and the provider it spends that
//! credential at.
//!
//! An integration that is not connected, a broker nobody configured, a GitHub
//! App that needs reconnecting, a grant that is not there, an OAuth exchange
//! that failed, and the three refusals a repository-write mint can carry.
//!
//! `UZ-PROVIDER-*` is the other half of the same boundary: WHICH third party a
//! run may dial and at what price. Four of the five are about the priced
//! catalogue row naming that provider — a row this daemon owns — and they sit
//! here rather than with the request codes because the row exists only to
//! describe an outside vendor, so an operator reading a catalogue refusal is
//! already looking at the integration plane.

use super::ErrorCode;

/// The workspace has connected no integration under the requested name.
///
/// A 404, and the answer for BOTH "the vault holds no handle" and "the handle
/// names a connector this daemon does not carry" — a runner acts identically on
/// either, and telling them apart would make the mint an oracle for which
/// connectors a deployment ships.
pub const CRED_INTEGRATION_NOT_CONNECTED: ErrorCode = ErrorCode::declare("UZ-CRED-001");

/// This deployment has no credential broker wired.
///
/// A 503, and an OPERATOR's fault rather than a tenant's: the broker is a
/// boot-wired singleton, so its absence is a deployment that was never set up
/// to mint.
pub const CRED_BROKER_NOT_CONFIGURED: ErrorCode = ErrorCode::declare("UZ-CRED-002");

/// A self-managed selection named no credential to dial with.
///
/// The first rung of the write ladder: a tenant asking to bring its own key has
/// to say which one, and the mode is meaningless without it.
pub const PROVIDER_SECRET_REF_REQUIRED: ErrorCode = ErrorCode::declare("UZ-PROVIDER-001");

/// The credential a self-managed selection named does not exist.
///
/// Distinct from the rung above because the tenant DID answer: the name is
/// simply not one of this workspace's, and telling it apart from silence is
/// what makes the refusal actionable.
pub const PROVIDER_SECRET_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-PROVIDER-002");

/// The stored credential is not shaped like a provider key.
///
/// The row opened and its contents did not parse. It carries no detail about
/// WHAT did not parse, deliberately — the value is a credential.
pub const PROVIDER_SECRET_DATA_MALFORMED: ErrorCode = ErrorCode::declare("UZ-PROVIDER-003");

/// The selected provider/model pair has no priced catalogue row.
pub const PROVIDER_MODEL_NOT_IN_CATALOGUE: ErrorCode = ErrorCode::declare("UZ-PROVIDER-004");

/// A custom endpoint is missing, forbidden, or unsafe for its provider.
pub const PROVIDER_BASE_URL_INVALID: ErrorCode = ErrorCode::declare("UZ-PROVIDER-005");

/// No priced catalogue row matches the operator-supplied identifier.
pub const PROVIDER_MODEL_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-PROVIDER-006");

/// The active platform default still references the catalogue row.
pub const PROVIDER_MODEL_IN_USE: ErrorCode = ErrorCode::declare("UZ-PROVIDER-007");

/// A priced row already has the requested provider/model identity.
pub const PROVIDER_MODEL_EXISTS: ErrorCode = ErrorCode::declare("UZ-PROVIDER-008");

/// No platform key is configured for the active default.
///
/// An operator's fault, not a tenant's: the platform default is a
/// deployment-wide row and a tenant riding it cannot supply what is missing.
pub const PROVIDER_PLATFORM_KEY_MISSING: ErrorCode = ErrorCode::declare("UZ-PROVIDER-009");

/// The tenant has no primary workspace to resolve a credential against.
///
/// A self-managed key lives in a workspace's vault, so a tenant without one has
/// nowhere for the key to be.
pub const TENANT_NO_PRIMARY_WORKSPACE: ErrorCode = ErrorCode::declare("UZ-PROVIDER-010");

/// The `source_workspace_id` a platform-key write named does not exist.
///
/// Distinct from `INVALID_REQUEST`, which this shared until the split. The
/// id was well-formed and the caller is told to re-check what they typed, when
/// nothing they typed was wrong — the workspace is simply not there. Its
/// sibling refusal on the same handler, `PROVIDER_MODEL_NOT_IN_CATALOGUE`,
/// already draws that line for the model half of the same body.
pub const PROVIDER_SOURCE_WORKSPACE_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-PROVIDER-011");

/// The entry a tenant asked to remove is the one currently selected.
///
/// Refused rather than cascaded: dropping the active entry would leave the
/// selection pointing at nothing, and choosing a replacement is the tenant's
/// call.
pub const MODELS_DELETE_ACTIVE: ErrorCode = ErrorCode::declare("UZ-MODELS-001");

/// The credential a registry entry named does not exist.
///
/// The same fact as `PROVIDER_SECRET_NOT_FOUND` on a different surface, and
/// kept apart because the two answer different requests with different repairs.
pub const MODELS_SECRET_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-MODELS-002");

/// The tenant already registered this model against this credential.
pub const MODELS_DUPLICATE_ENTRY: ErrorCode = ErrorCode::declare("UZ-MODELS-003");

/// No registry entry has the requested identifier.
pub const MODELS_ENTRY_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-MODELS-004");

/// A model list continuation names another person, workspace or query.
pub const MODELS_CURSOR: ErrorCode = ErrorCode::declare("UZ-MODELS-005");

/// The model entry is referenced by one or more fleets.
///
/// Refused by `fk_fleets_tenant_model`: switch those fleets to another model
/// before removing this entry.
pub const MODELS_DELETE_IN_USE: ErrorCode = ErrorCode::declare("UZ-MODELS-006");

/// The GitHub App installation is gone.
///
/// Uninstalled or revoked, so no token can be minted from it. A HUMAN's remedy
/// — no amount of retrying reconnects an App somebody removed — which is why it
/// is its own code rather than a mint failure.
pub const GH_RECONNECT_REQUIRED: ErrorCode = ErrorCode::declare("UZ-GH-001");

/// GitHub did not return an installation token this daemon would hand over.
///
/// One code for both retry classes, deliberately: the runner reacts the same
/// way to a vendor outage and to a malformed exchange, and the class is the
/// broker's own concern. It also answers a token that came back reaching
/// FURTHER than the fleet declared — the exchange worked, the credential was
/// discarded, and a runner cannot be told the difference without being told
/// what it nearly received.
pub const GH_MINT_FAILED: ErrorCode = ErrorCode::declare("UZ-GH-002");

/// The fleet holds no approved grant for the integration it asked to mint.
///
/// Absent, pending and revoked all answer this: only an approved standing
/// decision admits anything, and a caller able to tell them apart would treat
/// pending as a maybe.
pub const GRANT_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-GRANT-001");

/// The revoke addressed a grant this fleet does not hold.
///
/// A 404 where [`GRANT_NOT_FOUND`] is a 403, and the difference is who is being
/// refused: that one tells a RUNNER its mint is ungranted, this tells an
/// OPERATOR the row they aimed at is not there. "Already revoked" answers the
/// same code on purpose — the revoke is idempotent in intent and the grant is
/// not usable either way, so telling the two apart would only invite a caller
/// to retry.
pub const GRANT_REVOKE_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-GRANT-002");

/// A connector's OAuth exchange was rejected.
///
/// The refresh-grant connectors' answer to BOTH a dead refresh token and a
/// failed exchange, where GitHub has two codes for the same pair. That
/// asymmetry is deliberate: a Zoho failure must never tell a runner to
/// reconnect a GitHub App, and the shared connector code is what stops it.
pub const CONNECTOR_OAUTH_EXCHANGE_FAILED: ErrorCode = ErrorCode::declare("UZ-CONN-006");

/// No operator has configured this deployment's app for the provider.
///
/// A 503, and an OPERATOR's fault rather than a tenant's: the `<provider>-app`
/// bag holds one OAuth app serving every workspace, so its absence is a
/// deployment that was never set up to connect that provider. Nothing a person
/// clicking Connect can do changes it, which is why it is not a 4xx.
pub const CONNECTOR_NOT_CONFIGURED: ErrorCode = ErrorCode::declare("UZ-CONN-001");

/// The connect callback's state was missing, forged, expired, or already used.
///
/// ONE code for all four, deliberately: a caller able to tell a forged state
/// from a spent one learns which check they got past, and every one of them has
/// the same remedy — start the connect again. The reason is in the operator's
/// log instead, where `afd_connector::state::Rejected` names it.
pub const CONNECTOR_STATE_INVALID: ErrorCode = ErrorCode::declare("UZ-CONN-002");

/// An outbound provider call timed out, or the provider was unreachable.
///
/// Distinct from [`CONNECTOR_OAUTH_EXCHANGE_FAILED`] beside it, and the
/// difference is what a person does next (RULE ECL): nothing was spent here, so
/// the same connect retried in a moment can still succeed, where a refused
/// exchange has burned its authorization code and must be started again.
pub const CONNECTOR_VENDOR_DEADLINE: ErrorCode = ErrorCode::declare("UZ-CONN-003");

/// The path named a provider this daemon ships no App ingress for.
///
/// A refusal rather than a dropped delivery, unlike the rest of the App ingress
/// family: every other non-acceptance there is a correctly-addressed delivery
/// this daemon chose not to act on, and this one is addressed to nothing at
/// all. Nobody is retrying it into existence, so there is no retry loop to
/// protect.
pub const CONNECTOR_UNKNOWN: ErrorCode = ErrorCode::declare("UZ-CONN-004");

/// A GitHub installation could not be proven to belong to the person connecting.
///
/// A 403 on the callback, and the whole GitHub archetype turns on it: a user
/// authorization proves the PERSON, and this is what refuses to bind an
/// installation that person cannot reach — none listed, more than one listed so
/// that choosing would be guessing an organisation, a claimed id the token does
/// not open, or an installation another workspace already routes. Nothing is
/// sealed or routed on this answer.
pub const CONNECTOR_INSTALLATION_OWNERSHIP: ErrorCode = ErrorCode::declare("UZ-CONN-008");

/// A GitHub installation listing was refused by the vendor.
///
/// Split from [`CONNECTOR_OAUTH_EXCHANGE_FAILED`] because they name different
/// LEGS of one connect, and the leg is what a reader acts on (RULE ECL). The
/// exchange code sends someone to the client secret and the redirect URI; this
/// one sends them to the App's own permissions and to the request the daemon
/// makes of `api.github.com`. Collapsing them cost a live diagnosis once
/// already: a connect whose exchange had SUCCEEDED reported that the provider
/// "refused the token exchange", because the second call — the installation
/// listing — raised the first call's code.
///
/// Distinct from [`CONNECTOR_INSTALLATION_OWNERSHIP`] too: that one is the
/// vendor answering, and the answer being none or several. This is the vendor
/// declining to answer at all.
pub const CONNECTOR_INSTALLATION_LISTING_FAILED: ErrorCode = ErrorCode::declare("UZ-CONN-009");

/// The workspace has no Pushover connection to send notifications to (409).
pub const NOTIFY_NOT_CONNECTED: ErrorCode = ErrorCode::declare("UZ-CONN-010");

/// The deployment has not configured `app-pushover` in the system workspace (503).
pub const NOTIFY_UNCONFIGURED: ErrorCode = ErrorCode::declare("UZ-CONN-011");

/// Pushover rejected the notification send with a non-429 client error (502).
pub const NOTIFY_VENDOR_REFUSED: ErrorCode = ErrorCode::declare("UZ-CONN-012");

/// The deployment's shared Pushover monthly message allowance is exhausted (429).
pub const NOTIFY_ALLOWANCE_EXHAUSTED: ErrorCode = ErrorCode::declare("UZ-CONN-013");

/// The outbound notification call timed out, returned 5xx, or could not reach Pushover (502).
pub const NOTIFY_DEADLINE_EXCEEDED: ErrorCode = ErrorCode::declare("UZ-CONN-014");
