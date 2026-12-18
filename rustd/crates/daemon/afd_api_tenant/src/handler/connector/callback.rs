//! `POST /v1/connectors/{provider}/callback` — the dashboard coming back with
//! the person's bearer after the provider returned the browser to it. It is the
//! only endpoint in this family that redeems a code or writes a connection.
//!
//! # Why the workspace check is in the handler and not in a layer
//!
//! Every other workspace-scoped verb names its workspace in the PATH, so
//! `Ownership::of(template)` mounts the check in front of the handler and a
//! handler cannot forget it. This template names no workspace: the workspace is
//! inside the signed state, which cannot be read until the signature has been
//! checked. So the check runs here, and it runs at the one point in the order
//! where it is both possible and still early enough — see below.
//!
//! # The order is the security property, and the types hold it
//!
//! Verify the state, check it against the person presenting it, re-authorise
//! the workspace, and only THEN consume the nonce. Consuming first would let
//! any authenticated person burn somebody else's in-flight connect by replaying
//! its callback URL. `afd_connector` makes that ordering a type — [`Spent`] is
//! constructible only by the spend, and the finish takes one — so this handler
//! could not reorder it if it tried.

use std::sync::Arc;

use af_core::error_code;
use af_core::id::Uuid7;
use af_crypto::secret::SecretString;
use afd_connector::{
    Archetype, Finishing, Landed, Provider, Rejected, callback, github, subscription,
};
use afd_tenant::workspace::crossing;
use axum::body::Bytes;
use axum::extract::{Path, RawQuery, State};
use axum::response::Response;
use http::Method;
use serde::Deserialize;

use super::landing::{connected, disconnected};
use super::{EVENT_WRITE, provider_of, state_secret, unconfigured};
use crate::auth::{Acting, PersonIdentity};
use crate::handler::{BrokenEscape, Refusal, decoded_parameter};
use crate::services::{TenantPlane, WorkspaceConnectors as _, WorkspaceOwnership as _};

/// The scoped event a refused callback is logged under.
const EVENT_REFUSED: &str = "connector_callback_refused";

/// The scoped event a failed ownership check is logged under.
const EVENT_OWNERSHIP: &str = "connector_callback_ownership_failed";

/// Query parameters a provider hands back, named once each (RULE UFS).
const PARAM_CODE: &str = "code";
/// See [`PARAM_CODE`].
const PARAM_STATE: &str = "state";
/// See [`PARAM_CODE`].
const PARAM_LOCATION: &str = "location";
/// See [`PARAM_CODE`].
const PARAM_INSTALLATION_ID: &str = "installation_id";

/// The refusal a callback carrying no state earns.
///
/// Without one there is nothing to verify and nothing to identify the
/// round-trip by, so it is refused before any store is asked.
const DETAIL_MISSING_STATE: &str = "Missing state";

/// The refusal a completion carrying no authorization code earns.
const DETAIL_MISSING_CODE: &str = "Missing code";

/// The refusal a subscription completion carrying no user key earns.
const DETAIL_MISSING_USER_KEY: &str = "Missing pushover_user_key";

/// The refusal a malformed JSON callback body earns.
const DETAIL_BAD_BODY: &str = "Invalid callback payload";

/// The refusal a query this daemon cannot decode earns.
const DETAIL_BAD_QUERY: &str = "Bad query string";

/// The refusal a claimed installation id that is not one earns.
///
/// Shape only — digits, bounded — checked before any store is asked; whether
/// the person REACHES it is the finish's.
const DETAIL_MALFORMED_INSTALLATION: &str = "Malformed installation_id";

/// The refusal a state that did not survive its checks earns.
///
/// ONE sentence for forged, expired, spent and foreign, matching the single
/// registry code: a caller able to tell them apart learns which check they got
/// past, and every one has the same remedy.
const DETAIL_STATE_INVALID: &str = "Invalid or expired connect state";

/// The refusal a caller who does not hold the state's workspace earns.
const DETAIL_FOREIGN_WORKSPACE: &str = "Workspace access denied";

/// The word a spent or expired single-use slot is logged under.
///
/// Not a [`Rejected`] variant, because it is not a verify outcome: the state
/// was genuine, and this round-trip had already been completed or had timed
/// out. The caller is told the same code either way — both mean start the
/// connect again — and this is what tells the two apart in an operator's log.
const REASON_SLOT_SPENT: &str = "state_slot_spent";

/// `POST /v1/connectors/{provider}/callback` — the dashboard, completing.
///
/// # Errors
/// `UZ-CONN-004` for an unshipped provider, `UZ-REQ-001` for a missing state or
/// code or a malformed `installation_id`, `UZ-CONN-002` for a state that is
/// forged, expired, spent or somebody else's, `UZ-AUTH-001` for a caller who
/// does not hold the workspace the state names, `UZ-CONN-001` for a provider
/// this deployment configured no app for, `UZ-CONN-008` for a GitHub
/// authorization that reaches no single installation this workspace may bind,
/// and the vendor and datastore failures the exchange can raise.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = "/v1/connectors/{provider}/callback",
    tag = afd_http::openapi::tag::CONNECTORS,
    operation_id = "connector_callback_complete",
    summary = "Complete a provider connection",
    description = concat!(
        "Completes browser authorization with a provider. Requires `connector:write`, ",
        "workspace access, and the person who started the connection. The server checks ",
        "these before using the one-time connection state or exchanging the provider code.",
    ),
    params(
        afd_http::openapi::path::Provider,
        afd_http::openapi::query::ConnectorState,
        afd_http::openapi::query::ConnectorCallback,
    ),
    request_body(
        content = Option<afd_api_wire::connector::ConnectorCallbackBody>,
        content_type = "application/json",
        description = "Optional JSON body used by subscription connectors to carry the user key out of URL query strings.",
    ),
    responses(
        (status = 200, description = "The grant landed and no dashboard page could be named to send the person to", body = afd_api_wire::connector::Connected<'_>),
        (status = 302, description = afd_http::openapi::FOUND),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        (status = 502, description = afd_http::openapi::BAD_GATEWAY),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn complete<D: TenantPlane>(
    State(services): State<Arc<D>>,
    Acting(principal): Acting,
    person: PersonIdentity,
    method: Method,
    Path(provider_segment): Path<String>,
    RawQuery(query): RawQuery,
    body: Bytes,
) -> Result<Response, Refusal> {
    let provider = provider_of(&provider_segment)?;
    let params = parse_callback_params(provider, query.as_deref().unwrap_or_default(), &body)?;
    let Some(admin) = services.platform_admin_workspace() else {
        return Err(unconfigured());
    };
    let (workspace, spent) = verify_and_spend_callback(
        &services,
        admin,
        provider,
        &principal,
        &person,
        method.as_str(),
        &params.state,
    )
    .await?;
    let redirect_uri = callback::relay_uri(services.dashboard(), provider);
    let landed = services
        .connectors()
        .finish(
            Finishing {
                admin,
                provider,
                spent: &spent,
                code: &params.code,
                location: params.location.as_deref(),
                installation_id: params.installation_id.as_deref(),
                user_key: params.user_key.as_ref(),
                unsubscribed: params.unsubscribed,
                redirect_uri: &redirect_uri,
                api_base_url: services.deployment(),
            },
            services.now(),
        )
        .await
        .map_err(Refusal::at(EVENT_WRITE))?;

    match landed {
        Landed::Connected => Ok(connected(services.as_ref(), &workspace)),
        Landed::Disconnected => Ok(disconnected(services.as_ref(), &workspace)),
        Landed::NotConfigured => Err(unconfigured()),
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CallbackBody {
    #[serde(default)]
    pushover_user_key: Option<SecretString>,
    #[serde(default)]
    pushover_unsubscribed: Option<bool>,
}

struct CallbackParams {
    state: String,
    code: String,
    location: Option<String>,
    installation_id: Option<String>,
    user_key: Option<SecretString>,
    unsubscribed: bool,
}

fn parse_callback_params(
    provider: Provider,
    query: &str,
    body: &[u8],
) -> Result<CallbackParams, Refusal> {
    let state = optional(query, PARAM_STATE)?
        .ok_or_else(|| Refusal::coded(error_code::INVALID_REQUEST, DETAIL_MISSING_STATE))?;
    let parsed_body: CallbackBody = if body.is_empty() {
        CallbackBody::default()
    } else {
        serde_json::from_slice(body)
            .map_err(|_bad| Refusal::coded(error_code::INVALID_REQUEST, DETAIL_BAD_BODY))?
    };
    let unsubscribed = parsed_body.pushover_unsubscribed.unwrap_or(false)
        || matches!(
            optional(query, subscription::PARAM_UNSUBSCRIBED)?.as_deref(),
            Some("1" | "true")
        );
    if matches!(provider.archetype(), Archetype::Subscription(_)) {
        let user_key = subscription::usable_user_key(parsed_body.pushover_user_key.as_ref());
        if !unsubscribed && user_key.is_none() {
            return Err(Refusal::coded(
                error_code::INVALID_REQUEST,
                DETAIL_MISSING_USER_KEY,
            ));
        }
        return Ok(CallbackParams {
            state,
            code: String::new(),
            location: None,
            installation_id: None,
            user_key,
            unsubscribed,
        });
    }
    let code = optional(query, PARAM_CODE)?
        .ok_or_else(|| Refusal::coded(error_code::INVALID_REQUEST, DETAIL_MISSING_CODE))?;
    let location = optional(query, PARAM_LOCATION)?;
    let installation_id = optional(query, PARAM_INSTALLATION_ID)?;
    if installation_id
        .as_deref()
        .is_some_and(|claimed| !github::is_installation_id(claimed))
    {
        return Err(Refusal::coded(
            error_code::INVALID_REQUEST,
            DETAIL_MALFORMED_INSTALLATION,
        ));
    }
    Ok(CallbackParams {
        state,
        code,
        location,
        installation_id,
        user_key: None,
        unsubscribed: false,
    })
}

async fn verify_and_spend_callback<D: TenantPlane>(
    services: &Arc<D>,
    admin: &Uuid7,
    provider: Provider,
    principal: &afd_auth::Principal,
    person: &PersonIdentity,
    method: &str,
    presented: &str,
) -> Result<(Uuid7, afd_connector::Spent), Refusal> {
    let secret = state_secret(services, admin).await?;
    // Step 1 — the signature, the window, and whether this is the person who started it.
    let verified = services
        .connectors()
        .verify(
            provider,
            &secret,
            presented,
            person.subject(),
            services.now(),
        )
        .map_err(|rejected| state_refused(provider, rejected.reason()))?;
    // Step 2 — re-authorise the workspace BEFORE spending the single-use nonce.
    let workspace = Uuid7::parse(verified.workspace())
        .map_err(|_unparseable| state_refused(provider, Rejected::Malformed.reason()))?;
    let access = services
        .workspaces()
        .authorize(principal, &workspace)
        .await
        .map_err(Refusal::at(EVENT_OWNERSHIP))?
        .ok_or_else(|| Refusal::coded(error_code::AUTH_FORBIDDEN, DETAIL_FOREIGN_WORKSPACE))?;
    crossing::audit(principal, &access, &workspace, method);
    // Step 3 — spend the single-use slot last and exactly once.
    let spent = services
        .connectors()
        .spend(provider, &verified)
        .await
        .map_err(Refusal::at(EVENT_WRITE))?
        .ok_or_else(|| state_refused(provider, REASON_SLOT_SPENT))?;
    Ok((workspace, spent))
}

/// One optional query parameter, decoded.
///
/// Every value here is the provider's, not this daemon's: an authorization code
/// is opaque and may carry any byte a vendor chose, so it decodes rather than
/// being read raw — see [`crate::handler::decoded_parameter`].
///
/// # Errors
/// `UZ-REQ-001` for a broken percent-escape.
fn optional(query: &str, name: &str) -> Result<Option<String>, Refusal> {
    decoded_parameter(query, name)
        .map(|value| value.map(std::borrow::Cow::into_owned))
        .map_err(|BrokenEscape| Refusal::coded(error_code::INVALID_REQUEST, DETAIL_BAD_QUERY))
}

/// The refusal a state that did not survive its checks earns.
///
/// The REASON goes to the operator and the code to the caller. That split is
/// the point: the word names which check failed, which is what an operator
/// debugging a connect needs, and telling the caller would hand an attacker a
/// probe for how far a forged state got.
fn state_refused(provider: Provider, reason: &'static str) -> Refusal {
    // Hoisted for the reason every other call-bearing log field in this crate
    // is: the `log` bridge duplicates the expression and llvm-cov scores the
    // dead copy.
    let provider_field = provider.id();
    tracing::debug!(provider = provider_field, reason, event = EVENT_REFUSED);
    Refusal::coded(error_code::CONNECTOR_STATE_INVALID, DETAIL_STATE_INVALID)
}
