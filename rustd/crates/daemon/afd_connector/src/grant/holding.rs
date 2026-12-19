//! What a workspace HOLDS once a connect has landed: whether the handle is
//! there, what a person sees it called, and letting go of it.
//!
//! The read half of [`super::Grants`], where the module above is the write
//! half. A child module rather than a sibling because it acts through the same
//! two private handles the landing does — the vault the grant is sealed in and
//! the pool the routing rows live on — and Rust already scopes those to this
//! subtree. Reaching them from a sibling would need accessors, and an accessor
//! on a store is an invitation to make some other call through it.
//!
//! # Public metadata stays separate from tokens
//!
//! The catalogue opens a bounded batch of registered handles to read labels.
//! [`Connection`] holds only public metadata, while [`BotIdentity`] carries a
//! zeroing token for outbound calls. No status response can serialize a token.
//!
//! # A disconnect leaves the provider alone
//!
//! It removes this daemon's sealed handle and the rows that route the
//! provider's events back, and it revokes nothing at the vendor. That is the
//! property that makes reconnecting always available: a person whose token was
//! revoked upstream, or whose install drifted, presses Connect again and the
//! flow starts clean.

use af_core::id::Uuid7;
use af_core::json::non_empty_str;
use af_crypto::secret::SecretString;
use afd_vault::{Deleted, Kind, SecretName};
use sqlx::Acquire as _;

use super::Grants;
use super::install_rows::{InstallRow, hosted_mcp_slugs_on, workspace_install_on};
use super::parse::{HANDLE_BOT_TOKEN, HANDLE_BOT_USER_ID, HANDLE_INTEGRATION};
use crate::error::{Result, query};
use crate::provider::Provider;
use crate::sql;
use serde_json::Value;

/// The bot a workspace's grant speaks as.
///
/// Not `Clone`: the token is zeroed on drop, and a copy would outlive that.
#[derive(Debug)]
pub struct BotIdentity {
    /// What a call to the provider's API spends.
    pub token: SecretString,
    /// The id the provider knows the bot by, when the grant recorded one.
    pub user_id: Option<String>,
}

/// The context a failed routing-row delete reports under.
const CONTEXT_FORGET: &str = "forget a workspace's connector routing rows";

/// One workspace's connection to one provider, as a reader sees it.
///
/// Carries no token and no field that could hold one: the whole point of this
/// type is that the status surface answers from it, so a field added here is a
/// field a dashboard renders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    /// What a person sees this connection called — the workspace, site or team
    /// the grant is scoped to.
    ///
    /// `None` for a landed handle that carries no label, which is a real state
    /// rather than a broken one: a provider whose answer named nothing still
    /// connected.
    pub label: Option<String>,
}

/// What a disconnect found.
///
/// A value rather than a `bool`, for the reason [`afd_vault::Deleted`] is one:
/// both outcomes answer 204, so nothing at the edge would force a caller to
/// remember which way round the boolean read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forgotten {
    /// A handle was held and is now gone.
    Disconnected,
    /// This workspace held no handle for the provider. The request got what it
    /// wanted.
    AlreadyAbsent,
}

impl Grants {
    /// This workspace's connection to `provider`, or nothing.
    ///
    /// `None` for every shape that is not a landed grant — no row, a body that
    /// is not an object, an object with no [`HANDLE_INTEGRATION`] marker. The
    /// marker is what separates a handle this daemon wrote from any other
    /// document stored under the same name, and a reader that skipped it would
    /// report a workspace as connected because somebody stored a secret called
    /// `slack`.
    ///
    /// # Errors
    /// Reports a datastore that would not answer and an envelope that would not
    /// open.
    pub async fn connection(
        &self,
        workspace: &Uuid7,
        provider: Provider,
    ) -> Result<Option<Connection>> {
        let name = SecretName::parse(provider.grant_key())?;
        let mut connection = self.database.acquire().await?;
        let Some(opened) = self
            .vault
            .load_on_with_kind(&mut connection, workspace, &name)
            .await?
        else {
            return Ok(None);
        };
        if opened.kind != Kind::Connection {
            return Ok(None);
        }
        let stored = opened.bytes;
        if provider == Provider::Slack {
            let Some(install) = workspace_install_on(&mut connection, workspace, provider).await?
            else {
                return Ok(None);
            };
            return Ok(Connection::from_slack(stored.expose(), &install.metadata));
        }
        if provider == Provider::Pushover {
            return Ok(Connection::from_pushover(stored.expose()));
        }
        if provider.mcp_resource().is_some() {
            let hosted = hosted_mcp_slugs_on(&mut connection, workspace).await?;
            return Ok(hosted
                .contains(provider.id())
                .then(|| Connection::from_hosted_mcp(stored.expose()))
                .flatten());
        }
        let install = workspace_install_on(&mut connection, workspace, provider).await?;
        let metadata = install.as_ref().map(|row| &row.metadata);
        Ok(Connection::from_bytes_with_metadata(
            provider,
            stored.expose(),
            metadata,
        ))
    }

    /// The bot this workspace's grant speaks as: its token, and the user id the
    /// provider knows it by.
    ///
    /// The ONE read in this module that opens an envelope for what is inside
    /// it rather than to answer a question about it, and it exists for exactly
    /// one caller: `afd_outbound`, delivering a fleet's answer back to the
    /// place the question came from. Nothing on the request path calls it —
    /// [`Connection`] is deliberately shaped so a status surface cannot.
    ///
    /// The id is what lets an inbound mention recognise the bot's own messages
    /// and its own leading mention; the token is what a thread re-read spends.
    /// One read, so the two can never come from different grants.
    ///
    /// The token is a [`SecretString`] because it is zeroed on drop, and a
    /// `String` would silently end that: the caller builds one `Authorization`
    /// header from it and has no reason to keep a copy.
    ///
    /// # Errors
    /// Reports a datastore that would not answer and an envelope that would not
    /// open. `None` for every shape that is not a landed grant carrying a token
    /// — no handle, a body that is not an object, an object with no
    /// [`HANDLE_INTEGRATION`] marker, a token field that is absent or empty;
    /// all mean this workspace cannot post as itself until somebody
    /// reconnects. A grant with a token and no user id answers the token with
    /// no id rather than nothing.
    pub async fn bot_identity(
        &self,
        workspace: &Uuid7,
        provider: Provider,
    ) -> Result<Option<BotIdentity>> {
        if provider == Provider::Slack {
            let name = SecretName::parse(provider.grant_key())?;
            let mut connection = self.database.acquire().await?;
            let Some(install) = workspace_install_on(&mut connection, workspace, provider).await?
            else {
                return Ok(None);
            };
            let Some(opened) = self
                .vault
                .load_on_with_kind(&mut connection, workspace, &name)
                .await?
            else {
                return Ok(None);
            };
            if opened.kind != Kind::Connection {
                return Ok(None);
            }
            let stored = opened.bytes;
            drop(connection);
            let Some(handle) = serde_json::from_slice::<Value>(stored.expose()).ok() else {
                return Ok(None);
            };
            let user_id = non_empty_str(&install.metadata, HANDLE_BOT_USER_ID).map(str::to_owned);
            return Ok(
                non_empty_str(&handle, HANDLE_BOT_TOKEN).map(|token| BotIdentity {
                    token: SecretString::new(token.to_owned()),
                    user_id,
                }),
            );
        }
        let handle = self.landed_handle(workspace, provider).await?;
        Ok(handle.and_then(|handle| {
            non_empty_str(&handle, HANDLE_BOT_TOKEN).map(|token| BotIdentity {
                token: SecretString::new(token.to_owned()),
                user_id: non_empty_str(&handle, HANDLE_BOT_USER_ID).map(str::to_owned),
            })
        }))
    }

    /// Reads both the verified landed vault handle and its `connector.installs`
    /// row on one pooled connection (`CNX`).
    pub(super) async fn landed_handle_with_install(
        &self,
        workspace: &Uuid7,
        provider: Provider,
    ) -> Result<Option<(Value, Option<InstallRow>)>> {
        let name = SecretName::parse(provider.grant_key())?;
        let mut connection = self.database.acquire().await?;
        let Some(opened) = self
            .vault
            .load_on_with_kind(&mut connection, workspace, &name)
            .await?
        else {
            return Ok(None);
        };
        if opened.kind != Kind::Connection {
            return Ok(None);
        }
        let stored = opened.bytes;
        let Some(handle) = serde_json::from_slice::<Value>(stored.expose()).ok() else {
            return Ok(None);
        };
        if !handle.is_object() {
            return Ok(None);
        }
        if provider == Provider::Slack {
            if non_empty_str(&handle, HANDLE_BOT_TOKEN).is_none() {
                return Ok(None);
            }
            let Some(install) = workspace_install_on(&mut connection, workspace, provider).await?
            else {
                return Ok(None);
            };
            return Ok(Some((handle, Some(install))));
        }
        if provider.mcp_resource().is_some() {
            let hosted = hosted_mcp_slugs_on(&mut connection, workspace).await?;
            return Ok(hosted.contains(provider.id()).then_some((handle, None)));
        }
        if non_empty_str(&handle, HANDLE_INTEGRATION) != Some(provider.id()) {
            return Ok(None);
        }
        let install = workspace_install_on(&mut connection, workspace, provider).await?;
        Ok(Some((handle, install)))
    }

    /// The handle this daemon landed for `provider`, or `None` for any other
    /// shape: no row, a body that is not JSON, or (for brokered providers) JSON
    /// without the [`HANDLE_INTEGRATION`] marker.
    pub(super) async fn landed_handle(
        &self,
        workspace: &Uuid7,
        provider: Provider,
    ) -> Result<Option<Value>> {
        Ok(self
            .landed_handle_with_install(workspace, provider)
            .await?
            .map(|(handle, _)| handle))
    }

    /// Forgets this workspace's connection to `provider`.
    ///
    /// One transaction over the sealed handle and the routing rows, because
    /// both live in this Postgres and either alone is a state a reader cannot
    /// detect: rows naming an account with no credential behind them, or a
    /// credential a second workspace can claim the account away from while it
    /// still mints. Unordered against a concurrent [`Grants::land`]; see the
    /// module note.
    ///
    /// # Errors
    /// Reports a datastore that would not answer and a vault that refused the
    /// delete; either rolls back both, so the connection is left as it was. A
    /// workspace holding no handle is [`Forgotten::AlreadyAbsent`], not an
    /// error — the caller wanted it gone and it is gone.
    pub async fn forget(&self, workspace: &Uuid7, provider: Provider) -> Result<Forgotten> {
        let name = SecretName::parse(provider.grant_key())?;
        let mut connection = self.database.acquire().await?;
        let mut transaction = connection.begin().await.map_err(query(CONTEXT_FORGET))?;
        let forgotten = match self
            .vault
            .directory()
            .delete_in(&mut transaction, workspace, &name)
            .await?
        {
            Deleted::Removed => Forgotten::Disconnected,
            Deleted::AlreadyAbsent => Forgotten::AlreadyAbsent,
        };
        if let Some(secret_key) = crate::webhook_reg::webhook_secret_key(provider) {
            let webhook_name = SecretName::parse(secret_key)?;
            let _deleted = self
                .vault
                .directory()
                .delete_in(&mut transaction, workspace, &webhook_name)
                .await?;
        }
        if let Some(resource) = provider.mcp_resource() {
            sqlx::query(include_str!("../mcp/sql/disconnect_hosted.sql"))
                .bind(workspace)
                .bind(provider.id())
                .bind(resource)
                .execute(&mut *transaction)
                .await
                .map_err(query(CONTEXT_FORGET))?;
        }
        sqlx::query(sql::DELETE_WORKSPACE_INSTALLS)
            .bind(provider.id())
            .bind(workspace)
            .execute(&mut *transaction)
            .await
            .map_err(query(CONTEXT_FORGET))?;
        transaction.commit().await.map_err(query(CONTEXT_FORGET))?;

        // `delete_in` leaves logging to its caller, so this line also says
        // whether a credential went: the vault's own `secret_deleted` is not
        // emitted on this path.
        let credential_removed = matches!(forgotten, Forgotten::Disconnected);
        let (workspace_id, provider) = (workspace.as_str(), provider.id());
        tracing::debug!(
            workspace_id,
            provider,
            credential_removed,
            event = "connector_disconnected_workspace"
        );
        {
            let event = &"connector_disconnected";
            tracing::info!(provider, credential_removed, event);
        };
        Ok(forgotten)
    }
}

#[cfg(test)]
#[path = "holding_tests.rs"]
mod tests;

#[path = "catalogue.rs"]
mod catalogue;
