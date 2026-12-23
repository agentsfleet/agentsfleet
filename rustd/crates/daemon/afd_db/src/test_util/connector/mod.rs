//! The `fleet.access_restrictions`, `fleet.repositories`, and `connector.installs`
//! rows a suite seeds, spelled once, the way [`super::FleetSeed`] seeds a fleet.

use af_core::id::Uuid7;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use sqlx::PgExecutor;

use crate::{Result, error};

/// Every column an access-restriction seed sets.
const INSERT_ACCESS_RESTRICTION: &str = include_str!("sql/insert_access_restriction.sql");

/// Every column a fleet-repository seed sets.
const INSERT_FLEET_REPOSITORY: &str = include_str!("sql/insert_fleet_repository.sql");

/// Every column an install seed sets.
const INSERT_INSTALL: &str = include_str!("sql/insert_install.sql");

const CONTEXT_RESTRICTION: &str = "seed an access restriction";
const CONTEXT_REPOSITORY: &str = "seed a fleet repository";
const CONTEXT_INSTALL: &str = "seed a connector install";

/// Default actor recorded on fixture-seeded restrictions.
const FIXTURE_ACTOR: &str = "fixture";

/// One per-fleet access restriction blocking `(resource_namespace, resource_name)`.
#[derive(Debug, Clone, Copy)]
#[must_use = "a seed writes nothing until `insert` runs"]
pub struct AccessRestrictionSeed<'a> {
    fleet_id: &'a Uuid7,
    resource_namespace: &'a str,
    resource_name: &'a str,
    actor: &'a str,
    created_at: Option<Timestamp>,
}

impl<'a> AccessRestrictionSeed<'a> {
    /// A restriction on `fleet_id` blocking `(resource_namespace, resource_name)`.
    pub const fn new(
        fleet_id: &'a Uuid7,
        resource_namespace: &'a str,
        resource_name: &'a str,
    ) -> Self {
        Self {
            fleet_id,
            resource_namespace,
            resource_name,
            actor: FIXTURE_ACTOR,
            created_at: None,
        }
    }

    /// Who created the restriction.
    pub const fn actor(mut self, actor: &'a str) -> Self {
        self.actor = actor;
        self
    }

    /// Stamps `created_at` with `instant`.
    pub const fn at(mut self, instant: Timestamp) -> Self {
        self.created_at = Some(instant);
        self
    }

    /// Writes the row, answering the restriction's minted id.
    ///
    /// # Errors
    /// [`crate::Error`] when the insert fails: a missing fleet or duplicate restriction.
    pub async fn insert<'e>(self, executor: impl PgExecutor<'e>) -> Result<Uuid7> {
        let id = super::mint_id();
        sqlx::query(INSERT_ACCESS_RESTRICTION)
            .bind(&id)
            .bind(self.fleet_id)
            .bind(self.resource_namespace)
            .bind(self.resource_name)
            .bind(self.actor)
            .bind(self.created_at.map(Timestamp::to_sqlx))
            .execute(executor)
            .await
            .map_err(|source| error::query(CONTEXT_RESTRICTION, source))?;
        Ok(id)
    }
}

/// One provider-agnostic checkout repository configured on a fleet.
#[derive(Debug, Clone, Copy)]
#[must_use = "a seed writes nothing until `insert` runs"]
pub struct FleetRepositorySeed<'a> {
    fleet_id: &'a Uuid7,
    provider: &'a str,
    repository: &'a str,
    base_branch: Option<&'a str>,
    created_at: Option<Timestamp>,
}

impl<'a> FleetRepositorySeed<'a> {
    /// Configures `repository` on `provider` for `fleet_id`.
    pub const fn new(fleet_id: &'a Uuid7, provider: &'a str, repository: &'a str) -> Self {
        Self {
            fleet_id,
            provider,
            repository,
            base_branch: None,
            created_at: None,
        }
    }

    /// Pins the checkout base branch.
    pub const fn base_branch(mut self, branch: &'a str) -> Self {
        self.base_branch = Some(branch);
        self
    }

    /// Stamps `created_at` with `instant`.
    pub const fn at(mut self, instant: Timestamp) -> Self {
        self.created_at = Some(instant);
        self
    }

    /// Writes the row, answering the repository row's minted id.
    ///
    /// # Errors
    /// [`crate::Error`] when the insert fails: a missing fleet or duplicate repository.
    pub async fn insert<'e>(self, executor: impl PgExecutor<'e>) -> Result<Uuid7> {
        let id = super::mint_id();
        sqlx::query(INSERT_FLEET_REPOSITORY)
            .bind(&id)
            .bind(self.fleet_id)
            .bind(self.provider)
            .bind(self.repository)
            .bind(self.base_branch)
            .bind(self.created_at.map(Timestamp::to_sqlx))
            .execute(executor)
            .await
            .map_err(|source| error::query(CONTEXT_REPOSITORY, source))?;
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
