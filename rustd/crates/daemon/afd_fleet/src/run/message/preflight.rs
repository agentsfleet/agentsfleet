//! Single-query read-only preflight for [`super::RunService::message_for_standing`].
//!
//! Reads per-fleet vault access restriction, optional proactive connection
//! existence, workspace `custom_secret` key names, and enabled organization MCP
//! servers in one `UNION ALL` statement over a single MVCC snapshot. Zero
//! ciphertext, DEK, nonce, or tag columns are projected.

use af_core::id::Uuid7;
use afd_api_wire::access::namespace;
use afd_app::Provider;
use afd_app::mcp::EnabledMcpRow;
use afd_app::slack::ChannelTarget;
use afd_vault::Kind;
use serde_json::Value;
use sqlx::PgConnection;

use crate::error::{Result, message_no_channel, query};
use crate::run::deliver::ScrubberMetadata;
use crate::run::delivery::parse_reply_destination;
use crate::run::standing::Standing;

const CONTEXT_PREFLIGHT: &str = "message preflight";
const MESSAGE_PREFLIGHT: &str = include_str!("../sql/message_preflight.sql");

const ROW_KIND_RESTRICTED: &str = "restricted";
const ROW_KIND_CONNECTED: &str = "connected";
const ROW_KIND_WORKSPACE_SECRET: &str = "workspace_secret";
const ROW_KIND_MCP_SERVER: &str = "mcp_server";

/// Resolved delivery target before any database preflight query runs.
pub(super) struct MessageTarget {
    pub(super) provider: Provider,
    pub(super) destination: String,
    pub(super) check_connection: bool,
}

/// Pure target resolution: returns `MessageNoChannel` before any SQL runs on
/// a thread reply with no recorded reply destination.
pub(super) fn resolve_target(
    standing: &Standing,
    channel: Option<&ChannelTarget>,
) -> Result<MessageTarget> {
    if let Some(target) = channel {
        let destination = match target {
            ChannelTarget::Id(value) | ChannelTarget::Name(value) => value.clone(),
        };
        return Ok(MessageTarget {
            provider: Provider::Slack,
            destination,
            check_connection: true,
        });
    }
    let reply = standing
        .reply
        .as_ref()
        .and_then(|(app, address)| {
            parse_reply_destination(&standing.fleet_id, &standing.turn_id, app, address.clone())
        })
        .ok_or_else(message_no_channel)?;
    Ok(MessageTarget {
        provider: reply.provider,
        destination: reply.address,
        check_connection: false,
    })
}

/// Decoded non-secret preflight state for one interim message call.
#[derive(Default)]
pub(super) struct MessagePreflight {
    pub(super) restricted: bool,
    pub(super) connected: bool,
    pub(super) scrubber: ScrubberMetadata,
}

#[derive(sqlx::FromRow)]
struct PreflightRow {
    row_kind: String,
    key_name: Option<String>,
    slug: Option<String>,
    display_name: Option<String>,
    endpoint_url: Option<String>,
    auth_kind: Option<String>,
    secret_name: Option<String>,
    auth_header: Option<String>,
    app: Option<Value>,
}

/// Reads access restriction, optional proactive connection existence, and
/// scrubber metadata in one round-trip on the caller's connection.
pub(super) async fn read_on(
    connection: &mut PgConnection,
    fleet_id: &Uuid7,
    tenant_id: &Uuid7,
    workspace_id: &Uuid7,
    grant_key: &str,
    check_connection: bool,
) -> Result<MessagePreflight> {
    let rows: Vec<PreflightRow> = sqlx::query_as(MESSAGE_PREFLIGHT)
        .bind(fleet_id)
        .bind(namespace::VAULT)
        .bind(grant_key)
        .bind(tenant_id)
        .bind(workspace_id)
        .bind(check_connection)
        .bind(Kind::CustomSecret.as_str())
        .bind(Kind::McpToken.as_str())
        .bind(Kind::Connection.as_str())
        .bind(ROW_KIND_RESTRICTED)
        .bind(ROW_KIND_CONNECTED)
        .bind(ROW_KIND_WORKSPACE_SECRET)
        .bind(ROW_KIND_MCP_SERVER)
        .fetch_all(connection)
        .await
        .map_err(query(CONTEXT_PREFLIGHT))?;
    Ok(decode_rows(rows))
}

fn decode_rows(rows: Vec<PreflightRow>) -> MessagePreflight {
    let mut preflight = MessagePreflight::default();
    for row in rows {
        match row.row_kind.as_str() {
            ROW_KIND_RESTRICTED => preflight.restricted = true,
            ROW_KIND_CONNECTED => preflight.connected = true,
            ROW_KIND_WORKSPACE_SECRET => {
                if let Some(key_name) = row.key_name {
                    preflight.scrubber.workspace_names.push(key_name);
                }
            }
            ROW_KIND_MCP_SERVER => {
                if let (Some(slug), Some(display_name), Some(endpoint_url), Some(auth_kind)) =
                    (row.slug, row.display_name, row.endpoint_url, row.auth_kind)
                    && let Some(enabled) = (EnabledMcpRow {
                        app: row.app,
                        slug,
                        display_name,
                        endpoint_url,
                        auth_kind,
                        secret_name: row.secret_name,
                        auth_header: row.auth_header,
                    })
                    .into_enabled()
                {
                    preflight.scrubber.enabled_mcp.push(enabled);
                }
            }
            _ => {}
        }
    }
    preflight
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank(row_kind: &str) -> PreflightRow {
        PreflightRow {
            row_kind: row_kind.to_owned(),
            key_name: None,
            slug: None,
            display_name: None,
            endpoint_url: None,
            auth_kind: None,
            secret_name: None,
            auth_header: None,
            app: None,
        }
    }

    #[test]
    fn decode_rows_populates_flags_secrets_and_mcp_servers_and_ignores_unknown_kinds() {
        let mut secret = blank(ROW_KIND_WORKSPACE_SECRET);
        secret.key_name = Some("api_token".to_owned());
        let mut mcp = blank(ROW_KIND_MCP_SERVER);
        mcp.slug = Some("linear".to_owned());
        mcp.display_name = Some("Linear".to_owned());
        mcp.endpoint_url = Some("https://mcp.linear.app".to_owned());
        mcp.auth_kind = Some("bearer".to_owned());
        mcp.secret_name = Some("linear_token".to_owned());

        let decoded = decode_rows(vec![
            blank(ROW_KIND_RESTRICTED),
            blank(ROW_KIND_CONNECTED),
            secret,
            mcp,
            blank("unexpected"),
        ]);

        assert!(decoded.restricted);
        assert!(decoded.connected);
        assert_eq!(decoded.scrubber.workspace_names, ["api_token"]);
        assert_eq!(
            decoded
                .scrubber
                .enabled_mcp
                .first()
                .map(|server| server.slug.as_str()),
            Some("linear")
        );
    }
}
