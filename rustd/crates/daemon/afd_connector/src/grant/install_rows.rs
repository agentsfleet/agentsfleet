//! Named Postgres row decoders for `connector.installs` and hosted
//! `connector.mcp_servers`, taking the caller's connection (`SQL-ROW` / `CNX`).

use std::collections::BTreeSet;

use af_core::id::Uuid7;
use serde_json::Value;

use crate::error::{Result, query};
use crate::provider::Provider;
use crate::sql;

/// Public installation metadata read from `connector.installs` for one provider.
#[derive(Debug, sqlx::FromRow)]
pub(super) struct InstallRow {
    pub external_account_id: String,
    pub metadata: Value,
}

/// Public installation metadata read across all providers for one organization.
#[derive(Debug, sqlx::FromRow)]
pub(super) struct TenantInstallRow {
    pub provider: String,
    pub metadata: Value,
}

pub(super) async fn tenant_install_on(
    connection: &mut sqlx::PgConnection,
    tenant: &Uuid7,
    provider: Provider,
) -> Result<Option<InstallRow>> {
    sqlx::query_as::<_, InstallRow>(sql::SELECT_TENANT_INSTALL)
        .bind(tenant)
        .bind(provider.id())
        .fetch_optional(connection)
        .await
        .map_err(query("read organization connector install"))
}

pub(super) async fn tenant_installs_on(
    connection: &mut sqlx::PgConnection,
    tenant: &Uuid7,
) -> Result<Vec<TenantInstallRow>> {
    sqlx::query_as::<_, TenantInstallRow>(sql::SELECT_TENANT_INSTALLS)
        .bind(tenant)
        .fetch_all(connection)
        .await
        .map_err(query("list organization connector installs"))
}

pub(super) async fn hosted_mcp_slugs_on(
    connection: &mut sqlx::PgConnection,
    tenant: &Uuid7,
) -> Result<BTreeSet<String>> {
    let names: Vec<String> = sqlx::query_scalar(sql::SELECT_HOSTED_MCP_SERVERS)
        .bind(tenant)
        .fetch_all(connection)
        .await
        .map_err(query("list hosted MCP servers"))?;
    Ok(names.into_iter().collect())
}

pub(super) async fn delete_tenant_installs_in(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    provider: Provider,
    tenant: &Uuid7,
) -> Result<()> {
    sqlx::query(sql::DELETE_TENANT_INSTALLS)
        .bind(provider.id())
        .bind(tenant)
        .execute(&mut **transaction)
        .await
        .map(|_| ())
        .map_err(query("clear organization connector install"))
}

pub(super) async fn link_slack_person_in(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tenant: &Uuid7,
    provider: Provider,
    external_account_id: &str,
    external_person_id: Option<&str>,
    subject: Option<&str>,
) -> Result<()> {
    if provider == Provider::Slack
        && let (Some(person), Some(subject)) = (external_person_id, subject)
    {
        let linked = link_person(
            &mut *transaction,
            tenant,
            external_account_id,
            person,
            subject,
        )
        .await?;
        if linked != 1 {
            return Err(crate::error::exchange_unreadable());
        }
    }
    Ok(())
}

/// Link a verified provider person only while their organization membership is current.
///
/// # Errors
/// Reports a database failure; an ineligible person returns zero affected rows.
#[doc(hidden)]
pub async fn link_person(
    connection: &mut sqlx::PgConnection,
    tenant: &Uuid7,
    team: &str,
    person: &str,
    subject: &str,
) -> Result<u64> {
    sqlx::query(include_str!("sql/link_person.sql"))
        .bind(tenant)
        .bind(team)
        .bind(person)
        .bind(subject)
        .execute(connection)
        .await
        .map(|result| result.rows_affected())
        .map_err(query(
            "link verified Slack person to current organization member",
        ))
}
