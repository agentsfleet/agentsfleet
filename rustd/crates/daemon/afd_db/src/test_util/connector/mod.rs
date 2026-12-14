//! The `connector.integration_grants` and `connector.installs` rows a suite
//! seeds, spelled once, the way [`super::FleetSeed`] seeds a fleet.
//!
//! A grant is what lets a fleet reach a service, and an install is what maps an
//! outside account to a workspace. The ingress, mint and callback suites each
//! need one before they can reach the path they prove.

use af_core::id::Uuid7;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use sqlx::PgExecutor;

use crate::{Result, error};

/// Every column a grant seed sets.
const INSERT_GRANT: &str = include_str!("sql/insert_grant.sql");

/// Every column an install seed sets.
const INSERT_INSTALL: &str = include_str!("sql/insert_install.sql");

const CONTEXT_GRANT: &str = "seed an integration grant";
const CONTEXT_INSTALL: &str = "seed a connector install";

/// The reason a seeded grant was requested for, when the suite names none.
const FIXTURE_REASON: &str = "fixture";

/// One fleet's grant over one service, of `grant_type`, in `status`. No scope,
/// neither approved nor revoked, and stamped by the database's `now()`, unless
/// the suite says so.
///
/// `grant_type` and `status` are arguments for the reason `FleetSeed`'s status is:
/// their spellings live above this crate, in `afd_api_wire::grant`.
#[derive(Debug, Clone, Copy)]
#[must_use = "a seed writes nothing until `insert` runs"]
pub struct GrantSeed<'a> {
    fleet_id: &'a Uuid7,
    service: &'a str,
    grant_type: &'a str,
    status: &'a str,
    scope: Option<&'a str>,
    approved_at: Option<Timestamp>,
    revoked_at: Option<Timestamp>,
    created_at: Option<Timestamp>,
}

impl<'a> GrantSeed<'a> {
    /// A grant of `service` to `fleet_id`, of `grant_type`, in `status`.
    pub const fn new(
        fleet_id: &'a Uuid7,
        service: &'a str,
        grant_type: &'a str,
        status: &'a str,
    ) -> Self {
        Self {
            fleet_id,
            service,
            grant_type,
            status,
            scope: None,
            approved_at: None,
            revoked_at: None,
            created_at: None,
        }
    }

    /// The GitHub scope in force, as the JSON a grant stores.
    pub const fn scope(mut self, scope: &'a str) -> Self {
        self.scope = Some(scope);
        self
    }

    /// When a person approved it.
    pub const fn approved(mut self, instant: Timestamp) -> Self {
        self.approved_at = Some(instant);
        self
    }

    /// When it was revoked.
    pub const fn revoked(mut self, instant: Timestamp) -> Self {
        self.revoked_at = Some(instant);
        self
    }

    /// Stamps both `created_at` and `updated_at` with `instant`.
    pub const fn at(mut self, instant: Timestamp) -> Self {
        self.created_at = Some(instant);
        self
    }

    /// Writes the row, answering the grant's minted id.
    ///
    /// # Errors
    /// [`crate::Error`] when the insert fails: a missing fleet, or a second
    /// grant of the same service.
    pub async fn insert<'e>(self, executor: impl PgExecutor<'e>) -> Result<Uuid7> {
        let id = super::mint_id();
        sqlx::query(INSERT_GRANT)
            .bind(&id)
            .bind(self.fleet_id)
            .bind(self.service)
            .bind(self.grant_type)
            .bind(self.status)
            .bind(self.scope)
            .bind(FIXTURE_REASON)
            .bind(self.approved_at.map(Timestamp::to_sqlx))
            .bind(self.revoked_at.map(Timestamp::to_sqlx))
            .bind(self.created_at.map(Timestamp::to_sqlx))
            .execute(executor)
            .await
            .map_err(|source| error::query(CONTEXT_GRANT, source))?;
        Ok(id)
    }
}

/// One outside account's install, mapped to a workspace, stamped by the
/// database's `now()` unless the suite says so.
#[derive(Debug, Clone, Copy)]
#[must_use = "a seed writes nothing until `insert` runs"]
pub struct InstallSeed<'a> {
    provider: &'a str,
    external_account_id: &'a str,
    workspace_id: &'a Uuid7,
    metadata_json: Option<&'a str>,
    created_at: Option<Timestamp>,
}

impl<'a> InstallSeed<'a> {
    /// `provider`'s account `external_account_id`, routed to `workspace_id`.
    pub const fn new(
        provider: &'a str,
        external_account_id: &'a str,
        workspace_id: &'a Uuid7,
    ) -> Self {
        Self {
            provider,
            external_account_id,
            workspace_id,
            metadata_json: None,
            created_at: None,
        }
    }

    /// Sets public non-secret JSON metadata stored in `connector.installs.metadata`.
    pub const fn metadata_json(mut self, metadata_json: &'a str) -> Self {
        self.metadata_json = Some(metadata_json);
        self
    }

    /// Stamps both `created_at` and `updated_at` with `instant`.
    pub const fn at(mut self, instant: Timestamp) -> Self {
        self.created_at = Some(instant);
        self
    }

    /// Writes the row, answering the install's minted id.
    ///
    /// # Errors
    /// [`crate::Error`] when the insert fails: a missing workspace, or the
    /// account already installed.
    pub async fn insert<'e>(self, executor: impl PgExecutor<'e>) -> Result<Uuid7> {
        let id = super::mint_id();
        sqlx::query(INSERT_INSTALL)
            .bind(&id)
            .bind(self.provider)
            .bind(self.external_account_id)
            .bind(self.workspace_id)
            .bind(self.created_at.map(Timestamp::to_sqlx))
            .bind(self.metadata_json)
            .execute(executor)
            .await
            .map_err(|source| error::query(CONTEXT_INSTALL, source))?;
        Ok(id)
    }
}
