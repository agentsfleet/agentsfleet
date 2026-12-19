//! Reading a provider's exchange answer as the handle this daemon will seal.
//!
//! # Two shapes, not five
//!
//! Slack answers an `{"ok":true,…}` envelope carrying a long-lived bot token
//! and the team it was installed on. The other three OAuth connectors answer
//! the ordinary `{access_token, refresh_token, expires_in}` triple RFC 6749
//! describes, and differ only in the extra fields their handle carries —
//! Zoho's data-centre base, Jira's cloud id. Splitting by shape keeps a new
//! provider a small delta, its extra fields, rather than a copied file.
//!
//! # `ok:false` is a REFUSED exchange, not an unreadable one
//!
//! Slack answers HTTP 200 with `{"ok":false,"error":"invalid_code"}` for a code
//! it will not redeem, so the transport says success and the exchange failed.
//! Reading the envelope is the only way to tell, which is why this is a parse
//! that can refuse rather than a deserialize that cannot.

use af_core::credential::FIELD_REFRESH_TOKEN;
use af_core::json::non_empty_str;
use af_crypto::secret::SecretString;
use jiff::Timestamp;
use serde_json::{Map, Value};

use crate::provider::Provider;

/// The field a handle names its own connector in.
///
/// Read by the runner plane when it opens the handle, so it is part of the
/// stored shape rather than a convenience.
pub(crate) const HANDLE_INTEGRATION: &str = "integration";

/// Handle fields, one spelling each (RULE UFS).
pub(crate) const HANDLE_BOT_TOKEN: &str = "bot_token";
/// See [`HANDLE_BOT_TOKEN`].
pub(crate) const HANDLE_BOT_USER_ID: &str = "bot_user_id";
/// See [`HANDLE_BOT_TOKEN`].
const HANDLE_TEAM_NAME: &str = "team_name";
/// See [`HANDLE_BOT_TOKEN`].
const HANDLE_SCOPES: &str = "scopes";
/// See [`HANDLE_BOT_TOKEN`].
const HANDLE_CONNECTED_AT: &str = "connected_at_ms";
/// See [`HANDLE_BOT_TOKEN`].
pub(crate) const HANDLE_LABEL: &str = "label";
/// Subscription user key stored in a Pushover connection handle.
pub const HANDLE_USER_KEY: &str = "user_key";

/// Wire fields of a provider's exchange answer, one spelling each.
const WIRE_OK: &str = "ok";
/// See [`WIRE_OK`].
const WIRE_ACCESS_TOKEN: &str = "access_token";
/// See [`WIRE_OK`].
const WIRE_EXPIRES_IN: &str = "expires_in";
/// See [`WIRE_OK`].
const WIRE_SCOPE: &str = "scope";
/// See [`WIRE_OK`].
const WIRE_TEAM: &str = "team";
/// See [`WIRE_OK`].
const WIRE_ID: &str = "id";
/// See [`WIRE_OK`].
const WIRE_NAME: &str = "name";
/// See [`WIRE_OK`]. Spelled apart from the handle field of the same name: one
/// is Slack's wire shape and the other is this daemon's stored shape, and
/// they are free to diverge even though they agree today.
const WIRE_BOT_USER_ID: &str = "bot_user_id";

/// What a provider install answer routes back to a workspace.
///
/// Carries public non-secret display and routing metadata (`team_name`,
/// `bot_user_id`, `scopes`, `label`, `site_url`, `api_domain`, `webhook_id`)
/// kept out of `vault.secrets`.
#[derive(Debug, Clone)]
pub struct Install {
    /// The provider's own id for the account — Slack's `team.id`, GitHub's
    /// installation id, Jira's `cloud_id`, Linear/Zoho `org_id`.
    pub external_account_id: String,
    /// What landing this row does to one another workspace already holds.
    pub claim: InstallClaim,
    /// Public non-secret metadata stored in `connector.installs.metadata`,
    /// never sealed into `vault.secrets`.
    pub metadata: Map<String, Value>,
}

/// How a routing row treats an account another workspace already routes.
///
/// Two answers because they are two situations. A Slack team reinstalling the
/// app into a different workspace is one account choosing again, and the row
/// follows it — `sql::UPSERT_INSTALL`'s whole reason. A GitHub installation is
/// an organisation's pull requests, and a second workspace claiming it is not
/// a choice this daemon may make for the first: the row stays, the connect is
/// refused (`docs/AUTH.md` §GitHub, the ownership code).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallClaim {
    /// The account follows the latest connect.
    Repoint,
    /// The account stays with the workspace that holds it; a second is refused.
    Exclusive,
}

/// A parsed grant: the document to seal, and the routing row it implies.
#[derive(Debug, Clone)]
pub struct Grant {
    /// OAuth-proved external person; absent for bot-only or non-Slack grants.
    pub external_person_id: Option<String>,
    /// The handle, as the runner plane will read it back.
    ///
    /// A `Map` rather than a struct per provider, because the shape IS
    /// per-provider and the sealer takes a document either way — five structs
    /// would be five serializers for one write.
    pub handle: Map<String, Value>,
    /// The reverse-routing row, for the one archetype that has inbound events.
    pub install: Option<Install>,
}

/// Slack's `oauth.v2.access` answer, as a handle and an install row.
///
/// `None` for `{"ok":false}` and for any answer missing a field the handle
/// cannot be built without — see the module note on why 200 is not enough.
#[must_use]
pub fn slack(body: &Value) -> Option<Grant> {
    if body.get(WIRE_OK)?.as_bool() != Some(true) {
        return None;
    }
    let team = body.get(WIRE_TEAM)?;
    let team_id = non_empty_str(team, WIRE_ID)?;
    let scope = non_empty_str(body, WIRE_SCOPE).unwrap_or_default();

    let mut handle = Map::new();
    handle.insert(
        HANDLE_BOT_TOKEN.into(),
        non_empty_str(body, WIRE_ACCESS_TOKEN)?.into(),
    );

    let mut metadata = Map::new();
    metadata.insert(
        HANDLE_BOT_USER_ID.into(),
        non_empty_str(body, WIRE_BOT_USER_ID)?.into(),
    );
    if let Some(team_name) = non_empty_str(team, WIRE_NAME) {
        metadata.insert(HANDLE_TEAM_NAME.into(), team_name.into());
    }
    if !scope.is_empty() {
        metadata.insert(HANDLE_SCOPES.into(), scope.into());
    }

    Some(Grant {
        external_person_id: body
            .get("authed_user")
            .and_then(|user| non_empty_str(user, WIRE_ID))
            .filter(|id| garde::Validate::validate(&SlackPerson { value: id }).is_ok())
            .map(str::to_owned),
        handle,
        install: Some(Install {
            external_account_id: team_id.to_owned(),
            claim: InstallClaim::Repoint,
            metadata,
        }),
    })
}

#[derive(garde::Validate)]
struct SlackPerson<'a> {
    #[garde(length(bytes, min = 2, max = 64), pattern(r"^[UW][A-Z0-9]+$"))]
    value: &'a str,
}

/// The refresh-token triple, as the handle a broker later mints from.
///
/// `extras` are the provider's own additions — Zoho's accounts base, Jira's
/// cloud id — merged in by the caller that knows them, which is what keeps this
/// one parse for three connectors.
///
/// `None` for an answer missing any of the three: an access token with no
/// refresh token is a credential that expires and cannot be renewed, which
/// would look connected and stop working within the hour.
#[must_use]
pub fn refresh_triple(
    provider: Provider,
    body: &Value,
    label: Option<&str>,
    connected_at: Timestamp,
    extras: Map<String, Value>,
) -> Option<Grant> {
    // Validate the complete exchange, but never persist the initial access token.
    // The broker mints from the refresh token and caches its own access expiry.
    body.get(WIRE_EXPIRES_IN)?.as_i64()?;
    non_empty_str(body, WIRE_ACCESS_TOKEN)?;

    let mut handle = extras;
    handle.insert(HANDLE_INTEGRATION.into(), provider.id().into());
    handle.insert(
        FIELD_REFRESH_TOKEN.into(),
        non_empty_str(body, FIELD_REFRESH_TOKEN)?.into(),
    );
    handle.insert(
        HANDLE_CONNECTED_AT.into(),
        connected_at.as_millisecond().into(),
    );
    // Keep `label` out of `vault.secrets` when the caller attaches an install row
    // (`connector.installs.metadata` holds public display labels); retain it only
    // as a fallback when no install row exists.
    if let Some(label) = label.filter(|value| !value.is_empty()) {
        handle.insert(HANDLE_LABEL.into(), label.into());
    }

    Some(Grant {
        external_person_id: None,
        handle,
        install: None,
    })
}

/// Pushover's subscription handle: the validated user key with no install row.
#[must_use]
pub fn pushover(user_key: &SecretString, connected_at: Timestamp) -> Grant {
    let mut handle = Map::new();
    handle.insert(HANDLE_INTEGRATION.into(), Provider::Pushover.id().into());
    handle.insert(HANDLE_USER_KEY.into(), user_key.expose().into());
    handle.insert(
        HANDLE_CONNECTED_AT.into(),
        connected_at.as_millisecond().into(),
    );
    Grant {
        external_person_id: None,
        handle,
        install: None,
    }
}

#[cfg(test)]
mod tests;
