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

/// Public installation metadata read across all providers for one workspace.
#[derive(Debug, sqlx::FromRow)]
pub(super) struct WorkspaceInstallRow {
    pub provider: String,
    pub metadata: Value,
}

/// Hosted MCP server row verified against its provider's canonical resource URL.
#[derive(Debug, sqlx::FromRow)]
struct HostedMcpRow {
    name: String,
    endpoint_url: String,
}

pub(super) async fn workspace_install_on(
    connection: &mut sqlx::PgConnection,
    workspace: &Uuid7,
    provider: Provider,
) -> Result<Option<InstallRow>> {
    sqlx::query_as::<_, InstallRow>(sql::SELECT_WORKSPACE_INSTALL)
        .bind(workspace)
        .bind(provider.id())
        .fetch_optional(connection)
        .await
        .map_err(query("read workspace connector install"))
}

pub(super) async fn workspace_installs_on(
    connection: &mut sqlx::PgConnection,
    workspace: &Uuid7,
) -> Result<Vec<WorkspaceInstallRow>> {
    sqlx::query_as::<_, WorkspaceInstallRow>(sql::SELECT_WORKSPACE_INSTALLS)
        .bind(workspace)
        .fetch_all(connection)
        .await
        .map_err(query("list workspace connector installs"))
}

pub(super) async fn hosted_mcp_slugs_on(
    connection: &mut sqlx::PgConnection,
    workspace: &Uuid7,
    providers: &[Provider],
) -> Result<BTreeSet<String>> {
    let rows: Vec<HostedMcpRow> = sqlx::query_as(sql::SELECT_HOSTED_MCP_SERVERS)
        .bind(workspace)
        .fetch_all(connection)
        .await
        .map_err(query("list hosted MCP servers"))?;
    Ok(rows
        .into_iter()
        .filter(|row| {
            providers
                .iter()
                .find(|p| p.id() == row.name)
                .and_then(|p| p.mcp_resource())
                == Some(row.endpoint_url.as_str())
        })
        .map(|row| row.name)
        .collect())
}

pub(super) async fn delete_workspace_installs_in(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    provider: Provider,
    workspace: &Uuid7,
) -> Result<()> {
    sqlx::query(sql::DELETE_WORKSPACE_INSTALLS)
        .bind(provider.id())
        .bind(workspace)
        .execute(&mut **transaction)
        .await
        .map(|_| ())
        .map_err(query("clear workspace connector install"))
}

pub(super) async fn link_slack_person_in(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    workspace: &Uuid7,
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
            workspace,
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

/// Link a verified provider person only while their workspace membership is current.
///
/// # Errors
/// Reports a database failure; an ineligible person returns zero affected rows.
#[doc(hidden)]
pub async fn link_person(
    connection: &mut sqlx::PgConnection,
    workspace: &Uuid7,
    team: &str,
    person: &str,
    subject: &str,
) -> Result<u64> {
    sqlx::query(include_str!("sql/link_person.sql"))
        .bind(workspace)
        .bind(team)
        .bind(person)
        .bind(subject)
        .execute(connection)
        .await
        .map(|result| result.rows_affected())
        .map_err(query(
            "link verified Slack person to current workspace member",
        ))
}
