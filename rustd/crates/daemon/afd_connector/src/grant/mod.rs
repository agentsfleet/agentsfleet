//! Landing a connection: the handle sealed in the vault, and the row that
//! routes the provider's events back.
//!
//! # The vault write is a claim-then-replace, and the order is deliberate
//!
//! `afd_vault` offers a create that refuses a name already held and a replace
//! that refuses one that is not — deliberately, because the workspace secret
//! surface wants both refusals. A connect wants neither: connecting for the
//! first time and RECONNECTING are the same action to whoever pressed the
//! button, and a person told "you already connected Slack" when their token was
//! revoked has been given a dead end. So the create runs first and its
//! name-taken refusal is read as "this is a reconnect", not as a failure.
//!
//! Two connects racing on one provider resolve to one grant — whichever wrote
//! last — the outcome an advisory lock would give, reached without holding a
//! lock across a vendor call.
//!
//! # The grant and its routing row commit together
//!
//! A row saying "this Slack team belongs to this workspace" with no vaulted bot
//! token behind it is an ingress that resolves a workspace and then cannot
//! answer; a grant nothing routes to reads connected and receives nothing. So
//! [`Grants::land`] writes both in one transaction. Nothing orders it against
//! a concurrent Disconnect (`Grants::forget`): on a first connect the two can
//! interleave and leave a grant nothing routes to (accepted, PR #778).

pub mod handle;
pub mod holding;
mod install_rows;
pub mod parse;
mod stamp;

use af_core::error_code;
use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_db::Db;
use afd_vault::{SecretBody, SecretName, Vault};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;

use crate::error::{Result, query};
use crate::provider::Provider;
use crate::sql;

pub use self::handle::{ConnectorHandle, InstallWebhookContext, StaleWebhook};
pub use self::holding::{BotIdentity, Connection, Forgotten};
pub use self::install_rows::link_person;
pub use self::parse::{Grant, Install, InstallClaim};
use self::stamp::connected_at;

/// The context a failed install write reports under.
const CONTEXT_INSTALL: &str = "record a connector install";

/// The grant's handle as the bytes the vault seals.
///
/// Rendered through `RawValue` rather than handed over as a tree: the vault
/// stores the BYTES it was given, and `SecretBody` is the type that says those
/// bytes are a non-empty JSON object within bound.
///
/// # Errors
/// Reports a handle past the bound a vault row may hold, or one that would
/// not serialize, which a map of strings and integers never does.
fn handle_body(grant: &Grant) -> Result<SecretBody> {
    let raw = serde_json::value::to_raw_value(&grant.handle)?;
    Ok(SecretBody::parse(&raw)?)
}

/// Where a connection lands: the vault it is sealed in and the rows it routes.
///
/// Cheap to clone — [`Db`] is a handle over a shared pool and [`Vault`] holds
/// its key behind an `Arc`.
#[derive(Debug, Clone)]
pub struct Grants {
    /// Where the handle is sealed.
    vault: Vault,
    /// Where the routing row is written.
    database: Db,
    /// Where the routing row's identifier comes from.
    ///
    /// Held rather than built per call: an entropy source is a handle on the
    /// system's, and a connect is rare enough that the handle costs nothing and
    /// frequent enough that building one per call is pure waste.
    entropy: Entropy,
}

impl Grants {
    /// Exposes the underlying vault to sibling connector modules (such as MCP).
    pub(crate) const fn vault(&self) -> &Vault {
        &self.vault
    }
    /// Binds the store to an opened vault, pool and entropy source.
    #[must_use]
    pub const fn new(vault: Vault, database: Db, entropy: Entropy) -> Self {
        Self {
            vault,
            database,
            entropy,
        }
    }

    /// A connect stamp for a grant about to be sealed.
    #[must_use]
    pub fn stamp(&self, now: Timestamp) -> Timestamp {
        connected_at(now)
    }

    /// Seals `grant` for `workspace` and routes whatever it routes.
    ///
    /// # Errors
    /// Reports a datastore that would not answer, an envelope that would not
    /// seal, and a handle past the bound a vault row may hold. A name already
    /// held is NOT an error — see the module note on why a reconnect is the
    /// same action as a connect.
    ///
    /// # Panics
    /// Cannot — see [`handle_body`] for why its one `expect` is unreachable.
    pub async fn land(
        &self,
        workspace: &Uuid7,
        provider: Provider,
        grant: &Grant,
        now: Timestamp,
    ) -> Result<()> {
        self.land_for(workspace, provider, grant, now, None).await
    }

    pub(crate) async fn land_for(
        &self,
        workspace: &Uuid7,
        provider: Provider,
        grant: &Grant,
        now: Timestamp,
        subject: Option<&str>,
    ) -> Result<()> {
        let name = SecretName::parse(provider.grant_key())?;
        let body = handle_body(grant)?;

        // ONE transaction over both writes, because neither ordering is safe.
        //
        // The routing row says which workspace an account's inbound events
        // belong to; the vaulted grant is the credential outbound spends. They
        // describe the same installation and a reader that saw one without the
        // other would be wrong in a way nothing surfaces: a sealed grant
        // nothing routes reads CONNECTED while inbound resolves no workspace,
        // and on a RECONNECT a routing row naming the new installation beside
        // the old account's credential has inbound and outbound speaking to
        // different accounts under one workspace.
        //
        // So they commit together or not at all. `sqlx::Transaction` rolls back
        // when it is DROPPED, so every `?` below unwinds both writes without a
        // rollback path of its own — the argument `crate::delete`'s note makes
        // about compensating rollbacks being decoration.
        //
        // Nothing orders this against a concurrent Disconnect: the workspace
        // row cannot be locked by `api_runtime`, and Indy chose no lock over
        // one (Oct 20, 2026, PR #778).
        let mut transaction = sqlx::Transaction::begin(self.database.acquire().await?, None)
            .await
            .map_err(query(CONTEXT_INSTALL))?;
        let fleets = self
            .seal(&mut transaction, workspace, &name, &body, now)
            .await?;
        self.bind_hosted_mcp(&mut transaction, workspace, provider, now)
            .await?;

        self.sync_install_in(&mut transaction, workspace, provider, grant, now, subject)
            .await?;

        self.vault
            .commit_activity(transaction, fleets)
            .await
            .map_err(query(CONTEXT_INSTALL))?;

        // Hoisted: the `log` bridge duplicates field expressions and llvm-cov
        // scores the dead copy.
        let workspace_id = workspace.as_str();
        let provider = provider.id();
        // log-id-allowed: connector connect audit correlates workspace lifecycle across logs
        tracing::info!(workspace_id, provider, event = "connector_connected");
        Ok(())
    }

    /// Persists a vendor webhook identifier into `connector.installs.metadata`
    /// for the matching workspace, provider, and external account without
    /// re-sealing the vaulted grant. Returns the updated row count.
    ///
    /// # Errors
    /// Reports a datastore failure while updating the install row.
    pub async fn set_install_webhook_id(
        &self,
        workspace: &Uuid7,
        provider: Provider,
        external_account_id: &str,
        webhook_id: &str,
    ) -> Result<u64> {
        let mut conn = self.database.acquire().await?;
        let done = sqlx::query(sql::SET_INSTALL_WEBHOOK_ID)
            .bind(workspace)
            .bind(provider.id())
            .bind(webhook_id)
            .bind(external_account_id)
            .execute(&mut *conn)
            .await
            .map_err(query(CONTEXT_INSTALL))?;
        Ok(done.rows_affected())
    }

    /// Lists dynamic webhook installations for `provider` whose last update
    /// is at or before `cutoff`.
    ///
    /// # Errors
    /// Reports a datastore failure while querying `connector.installs`.
    pub async fn stale_webhooks(
        &self,
        provider: Provider,
        cutoff: Timestamp,
    ) -> Result<Vec<StaleWebhook>> {
        let mut conn = self.database.acquire().await?;
        sqlx::query_as::<_, StaleWebhook>(sql::SELECT_STALE_WEBHOOKS)
            .bind(provider.id())
            .bind(cutoff.to_sqlx())
            .fetch_all(&mut *conn)
            .await
            .map_err(query("list stale connector webhooks"))
    }

    async fn sync_install_in(
        &self,
        transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        workspace: &Uuid7,
        provider: Provider,
        grant: &Grant,
        now: Timestamp,
        subject: Option<&str>,
    ) -> Result<()> {
        if let Some(install) = grant.install.as_ref() {
            Self::route_in(
                transaction,
                workspace,
                provider,
                install,
                now,
                &self.entropy,
            )
            .await?;
            install_rows::link_slack_person_in(
                transaction,
                workspace,
                provider,
                &install.external_account_id,
                grant.external_person_id.as_deref(),
                subject,
            )
            .await
        } else {
            install_rows::delete_workspace_installs_in(transaction, provider, workspace).await
        }
    }

    async fn bind_hosted_mcp(
        &self,
        transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        workspace: &Uuid7,
        provider: Provider,
        now: Timestamp,
    ) -> Result<()> {
        let Some(resource) = provider.mcp_resource() else {
            return Ok(());
        };
        let id = self.entropy.uuid7(now)?;
        let inserted = sqlx::query(include_str!("../mcp/sql/connect_hosted.sql"))
            .bind(&id)
            .bind(workspace)
            .bind(provider.id())
            .bind(provider.display_name())
            .bind(resource)
            .bind(now.to_sqlx())
            .execute(&mut **transaction)
            .await
            .map_err(query("bind hosted MCP grant"))?;
        if inserted.rows_affected() == 0 {
            return Err(crate::error::raise::mcp_slug_taken());
        }
        Ok(())
    }

    /// Seals `body` under `name` inside the landing's transaction: a create,
    /// and a replace when the name is already held.
    ///
    /// The create's name-taken refusal is read as "this is a reconnect", not
    /// as a failure — see the module note on the claim-then-replace order.
    async fn seal(
        &self,
        transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        workspace: &Uuid7,
        name: &SecretName,
        body: &SecretBody,
        now: Timestamp,
    ) -> Result<afd_turns::view::activity::Announcement> {
        match self
            .vault
            .create_in(transaction, workspace, name, body, now)
            .await
        {
            Ok(fleets) => Ok(fleets),
            Err(refused) if refused.code() == error_code::SECRET_NAME_TAKEN => {
                let fleets = self
                    .vault
                    .replace_in(transaction, workspace, name, body)
                    .await?;
                Ok(fleets)
            }
            Err(other) => Err(other.into()),
        }
    }

    /// Points this provider account's inbound events at `workspace` in the
    /// caller's transaction so the row and vaulted grant land together.
    async fn route_in(
        transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        workspace: &Uuid7,
        provider: Provider,
        install: &Install,
        now: Timestamp,
        entropy: &Entropy,
    ) -> Result<()> {
        let id = entropy.uuid7(now)?;

        // Let go of any OTHER account this workspace still routes for the
        // provider, before claiming this one. The vault holds one handle per
        // workspace and provider, so a surviving second row would send that
        // account's deliveries here to be answered with the new account's
        // credential — the silent state this function's own note argues
        // against, reached by a second row rather than a half-written one.
        // Same transaction, so a claim that fails takes the release with it.
        sqlx::query(sql::RELEASE_OTHER_INSTALLS)
            .bind(provider.id())
            .bind(workspace)
            .bind(&install.external_account_id)
            .execute(&mut **transaction)
            .await
            .map_err(query(CONTEXT_INSTALL))?;

        let statement = match install.claim {
            InstallClaim::Repoint => sql::UPSERT_INSTALL,
            InstallClaim::Exclusive => sql::CLAIM_INSTALL,
        };
        let claimed = sqlx::query(statement)
            .bind(id)
            .bind(provider.id())
            .bind(&install.external_account_id)
            .bind(workspace)
            .bind(serde_json::Value::Object(install.metadata.clone()))
            .execute(&mut **transaction)
            .await
            .map_err(query(CONTEXT_INSTALL))?;
        // An exclusive claim that touched no row met one another workspace
        // holds. Raised inside the transaction, so the `?` above it unwinds
        // the vault write too — see the paragraph in [`Self::land`].
        if claimed.rows_affected() == 0 {
            return Err(crate::error::installation_held_elsewhere());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
