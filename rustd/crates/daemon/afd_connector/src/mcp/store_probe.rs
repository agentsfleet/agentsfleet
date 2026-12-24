//! Live remote MCP probing and probe-state persistence for [`McpServers`].

use std::time::Instant;

use af_core::id::Uuid7;
use af_crypto::secret::SecretString;
use af_observability::metrics::label::mcp::McpOutcome;
use af_observability::producers::mcp as mcp_metrics;
use afd_vault::SecretName;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;

use super::model::{
    AuthKind, MAX_PROBE_ERROR_LEN, McpServerRecord, ProbeOutcome, ProbedTool, extract_secret_token,
};
use super::probe::ProbeTarget;
use super::store::McpServers;
use crate::error::{Result, query, raise};

const RECORD_PROBE: &str = include_str!("sql/record_probe.sql");

impl McpServers {
    /// Renew an expired hosted OAuth token before a probe or runner obtains it.
    ///
    /// # Errors
    /// Returns a vault or OAuth failure when the grant cannot be renewed.
    pub async fn refresh_credential(
        &self,
        workspace: &Uuid7,
        secret: Option<&str>,
        now: Timestamp,
    ) -> Result<()> {
        if let Some(name) = secret
            && let Some(provider) = self
                .resolve(name)
                .await?
                .filter(|provider| provider.mcp_resource().is_some())
        {
            self.refresh_hosted(workspace, provider, now).await?;
        }
        Ok(())
    }

    async fn refresh_hosted(
        &self,
        workspace: &Uuid7,
        provider: crate::Provider,
        now: Timestamp,
    ) -> Result<()> {
        let refresh = self
            .hosted
            .as_ref()
            .ok_or_else(|| raise::mcp_probe_failed("OAuth application is unavailable"))?;
        refresh.ensure(self, workspace, provider, now).await
    }

    /// Runs live `initialize` + `tools/list` against the stored server, updating
    /// `cached_tool_count`, `last_probed_at`, and `last_probe_error`.
    ///
    /// Releases any Postgres connection before performing the remote HTTP call.
    ///
    /// # Errors
    /// Returns `UZ-MCP-001` if absent, `UZ-MCP-004` if auth secret disappeared,
    /// or `UZ-MCP-005` when the remote server fails to answer.
    pub async fn probe(
        &self,
        workspace: &Uuid7,
        id: &Uuid7,
        now: Timestamp,
    ) -> Result<ProbeOutcome> {
        let record = self.get(workspace, id).await?;
        self.probe_record(&record, now).await
    }

    /// Probes the exact workspace record authorized by the HTTP adapter.
    ///
    /// # Errors
    /// Fails if the credential is ineligible, the probe fails, or the record changes.
    pub async fn probe_record(
        &self,
        record: &McpServerRecord,
        now: Timestamp,
    ) -> Result<ProbeOutcome> {
        let secret_token = self.load_probe_secret(record, now).await?;
        let target = ProbeTarget {
            endpoint_url: &record.endpoint_url,
            auth_kind: record.auth_kind,
            auth_header: record.auth_header.as_deref(),
            secret_token: secret_token.as_ref(),
        };
        let probe_started = Instant::now();
        match self.probe.probe(&target).await {
            Ok(mut tools) => {
                mcp_metrics::probe_observed(McpOutcome::Ok, probe_started.elapsed());
                scrub_probed_tools(&mut tools, secret_token.as_ref());
                let tool_count = tools.len();
                let count_i32 = i32::try_from(tool_count).unwrap_or(i32::MAX);
                self.persist_probe(record, Some(count_i32), now, None)
                    .await?;
                Ok(ProbeOutcome {
                    tool_count,
                    tools,
                    probed_at: now,
                })
            }
            Err(err) => {
                mcp_metrics::probe_observed(McpOutcome::Failed, probe_started.elapsed());
                let summary: String = err.detail().chars().take(MAX_PROBE_ERROR_LEN).collect();
                if let Err(record_err) = self.persist_probe(record, None, now, Some(&summary)).await
                {
                    let (event, error_code, message) = (
                        &"mcp_probe_record_failed",
                        record_err.code().as_str(),
                        format_args!("failed to record MCP probe failure timestamp"),
                    );
                    tracing::warn!(message, event, error_code);
                }
                Err(err)
            }
        }
    }

    async fn load_probe_secret(
        &self,
        record: &McpServerRecord,
        now: Timestamp,
    ) -> Result<Option<SecretString>> {
        match (record.auth_kind, record.secret_name.as_deref()) {
            (AuthKind::None, _) => Ok(None),
            (AuthKind::BearerSecret | AuthKind::HeaderSecret, Some(raw_name)) => {
                let parsed_name = SecretName::parse(raw_name)
                    .map_err(|_invalid| raise::mcp_secret_not_found())?;
                let (expected_kind, hosted) = self
                    .ensure_secret_exists(
                        &record.workspace_id,
                        &parsed_name,
                        &record.endpoint_url,
                        record.auth_kind,
                    )
                    .await?;
                if let Some(provider) = hosted {
                    self.refresh_hosted(&record.workspace_id, provider, now)
                        .await?;
                }
                let opened = self
                    .vault
                    .load_with_kind(&record.workspace_id, &parsed_name)
                    .await?
                    .ok_or_else(raise::mcp_secret_not_found)?;
                if opened.kind != expected_kind {
                    return Err(raise::mcp_secret_not_found());
                }
                let token = extract_secret_token(opened.bytes.expose())
                    .ok_or_else(|| raise::mcp_probe_failed("Vault secret has no token field"))?;
                Ok(Some(token))
            }
            (AuthKind::BearerSecret | AuthKind::HeaderSecret, None) => {
                Err(raise::mcp_secret_not_found())
            }
        }
    }

    async fn persist_probe(
        &self,
        record: &McpServerRecord,
        tool_count: Option<i32>,
        now: Timestamp,
        probe_error: Option<&str>,
    ) -> Result<()> {
        let mut conn = self.database.acquire().await?;
        let updated = sqlx::query(RECORD_PROBE)
            .bind(&record.id)
            .bind(&record.workspace_id)
            .bind(tool_count)
            .bind(now.to_sqlx())
            .bind(probe_error)
            .bind(record.resource_version)
            .execute(conn.as_mut())
            .await
            .map_err(query("record workspace mcp probe"))?;
        if updated.rows_affected() == 0 {
            return Err(raise::mcp_version_conflict());
        }
        Ok(())
    }
}

fn scrub_probed_tools(tools: &mut Vec<ProbedTool>, secret_token: Option<&SecretString>) {
    if let Some(secret) = secret_token {
        for tool in tools.iter_mut() {
            if tool.name.contains(secret.expose()) {
                tool.name.clear();
            }
            if tool.description.contains(secret.expose()) {
                tool.description.clear();
            }
        }
        tools.retain(|tool| !tool.name.is_empty());
    }
}
