//! The shapes and refusals the secret verbs share.
//!
//! Split from `secret.rs` for the file-length cap. These three are the parts no
//! single verb owns: a refusal sentence two deletes could raise, the projection
//! the list emits, and the body reader both writing verbs go through so their
//! refusals are one sentence rather than two spellings of it.

use std::borrow::Cow;

use afd_auth::{Principal, Scope, require_scope};
use afd_connector::Provider;
use afd_fleet_lifecycle::SecretAccess;
use afd_vault::{Kind, SecretName, SecretSummary};
use axum::body::Bytes;

use afd_http::handler::Refusable;

use crate::handler::Refusal;

use super::{DETAIL_BODY_REQUIRED, DETAIL_MALFORMED_JSON, EVENT_DELETE, STATE_REFERENCED};

/// One stored projection, as the list emits it.
///
/// Access is answered only for a custom secret. A provider key or endpoint
/// reaches a run through the fleet's model, not through the names its setup
/// declares, so the declared names cannot say which fleets use it.
pub(super) fn summary<'a>(
    held: &'a SecretSummary,
    access: Option<&'a SecretAccess>,
) -> afd_api_wire::secret::SecretSummary<'a> {
    afd_api_wire::secret::SecretSummary {
        name: Cow::Borrowed(&held.name),
        created_at: held.created_at,
        kind: held.kind().as_str(),
        provider: held.provider().map(Cow::Borrowed),
        base_url: held.base_url().map(Cow::Borrowed),
        available_to: access
            .filter(|_| held.kind() == Kind::CustomSecret)
            .map(|access| {
                access.get(held.name.as_str()).map_or_default(|fleets| {
                    fleets
                        .iter()
                        .map(|fleet| afd_api_wire::secret::SecretFleet {
                            id: Cow::Owned(fleet.id.to_string()),
                            name: Cow::Borrowed(fleet.name.as_str()),
                        })
                        .collect()
                })
            }),
    }
}

/// Reads a request body as `T`, refusing anything that is not an object.
///
/// Shared by both writing verbs so their two refusals are one sentence. An
/// EMPTY body is told apart from a malformed one: the fleet install can default
/// to `{}` because every field there is optional, and here there would be no
/// secret to store.
pub(super) fn read_body<'b, T: serde::Deserialize<'b>>(body: &'b Bytes) -> Result<T, Refusal> {
    if body.is_empty() {
        return Err(Refusal::malformed(DETAIL_BODY_REQUIRED));
    }
    afd_http::handler::read_body::<T>(body)
        .map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED_JSON))
}

/// The connector whose connection `name` holds, if it is a grant key.
pub(super) fn connection_named(name: &SecretName) -> Option<Provider> {
    Provider::parse(name.as_str()).filter(|provider| provider.grant_key() == name.as_str())
}

/// The sentence a write to a name the daemon alone writes is refused with.
pub(super) const DETAIL_NAME_RESERVED: &str =
    "this secret is managed by the platform; it cannot be created, replaced or deleted";

/// Refuses a tenant write to the workspace's checkpoint key.
///
/// The row lives in the tenant's own vault and the list shows it, but its
/// bytes seal every checkpoint the workspace holds: a tenant write would leave
/// those checkpoints unreadable, or put the key in a tenant's hands.
pub(super) fn writable(name: &SecretName) -> Result<(), Refusal> {
    if name.as_str() == afd_vault::CHECKPOINT_KEY_NAME {
        return Err(Refusal::coded(
            af_core::error_code::SECRET_NAME_RESERVED,
            DETAIL_NAME_RESERVED,
        ));
    }
    Ok(())
}

/// What deleting a connection by its secret name needs beside `secret:write`.
///
/// That delete IS the connector's Disconnect, so it asks what Disconnect's own
/// route row asks; otherwise a key scoped to secrets could unplug a connector.
const DISCONNECT: &[Scope] = &[Scope::ConnectorWrite];

/// The guard's own sentence for that requirement, so both refusals read alike.
pub(super) const DETAIL_DISCONNECT_SCOPE: &str = "Requires scope connector:write";

/// Refuses a caller who may write secrets but may not disconnect a connector.
pub(super) fn may_disconnect(principal: &Principal) -> Result<(), Refusal> {
    require_scope(principal, DISCONNECT)
        .map_err(|denied| Refusal::coded(denied.code(), DETAIL_DISCONNECT_SCOPE))
}

/// The refusal a delete answers with, on either path.
pub(super) fn delete_refusal<E: Refusable>(referenced: bool, refused: E) -> Refusal {
    if referenced {
        Refusal::conflict_at(EVENT_DELETE, STATE_REFERENCED)(refused)
    } else {
        Refusal::at(EVENT_DELETE)(refused)
    }
}

#[cfg(test)]
mod tests {
    use super::writable;
    use afd_vault::SecretName;
    use axum::response::IntoResponse as _;

    /// The checkpoint key's name is refused as reserved, and any other name,
    /// a near-miss among them, passes.
    #[test]
    fn only_the_checkpoint_key_name_is_refused_as_reserved() {
        let reserved = SecretName::parse(afd_vault::CHECKPOINT_KEY_NAME);
        let refused = reserved
            .map(|name| writable(&name).map_err(|refusal| refusal.into_response().status()));
        assert!(matches!(refused, Ok(Err(http::StatusCode::FORBIDDEN))));
        for free in ["checkpoint_key2", "Checkpoint_key", "github", "checkpoint"] {
            let passed = SecretName::parse(free).map(|name| writable(&name).is_ok());
            assert!(matches!(passed, Ok(true)), "{free}");
        }
    }
}
