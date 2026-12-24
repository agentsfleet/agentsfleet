//! Workspace connector metadata, read with bounded batches of registered names
//! and `connector.installs` public metadata rows.

use super::{Connection, Grants};
use crate::grant::install_rows::{hosted_mcp_slugs_on, workspace_installs_on};
use crate::{Provider, Result};
use af_core::id::Uuid7;
use af_core::json::non_empty_str;
use afd_vault::{Kind, SecretName};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Metadata<'a> {
    #[serde(borrow)]
    integration: Option<std::borrow::Cow<'a, str>>,
    #[serde(borrow)]
    label: Option<&'a serde_json::value::RawValue>,
}

#[derive(Deserialize)]
struct SlackVault<'a> {
    #[serde(borrow)]
    bot_token: Option<&'a serde_json::value::RawValue>,
}

#[derive(Deserialize)]
struct HostedMcpVault<'a> {
    #[serde(borrow)]
    access_token: Option<&'a serde_json::value::RawValue>,
}

#[derive(Deserialize)]
struct PushoverVault<'a> {
    #[serde(borrow)]
    integration: Option<std::borrow::Cow<'a, str>>,
    #[serde(borrow)]
    user_key: Option<&'a serde_json::value::RawValue>,
}

fn has_non_empty_json_str(raw: Option<&serde_json::value::RawValue>) -> bool {
    raw.is_some_and(|value| {
        let bytes = value.get().as_bytes();
        bytes.len() > 2 && bytes.first() == Some(&b'"') && bytes.last() == Some(&b'"')
    })
}

fn label_from_install(provider: Provider, metadata: &Value) -> Option<String> {
    non_empty_str(metadata, "label")
        .or_else(|| {
            (provider == Provider::Slack)
                .then(|| non_empty_str(metadata, "team_name"))
                .flatten()
        })
        .map(str::to_owned)
}

impl Connection {
    /// Reads a Slack connection backed by `connector.installs.metadata` and a
    /// valid vault token object carrying `bot_token`, without allocating the
    /// token onto the heap.
    pub(super) fn from_slack(bytes: &[u8], install_metadata: &Value) -> Option<Self> {
        let vault: SlackVault<'_> = serde_json::from_slice(bytes).ok()?;
        if !has_non_empty_json_str(vault.bot_token) {
            return None;
        }
        let label = label_from_install(Provider::Slack, install_metadata);
        Some(Self { label })
    }

    /// Reads a hosted MCP connection backed by `connector.mcp_servers` and a
    /// valid vault token object carrying `access_token`, without allocating
    /// the token onto the heap.
    pub(super) fn from_hosted_mcp(bytes: &[u8]) -> Option<Self> {
        let vault: HostedMcpVault<'_> = serde_json::from_slice(bytes).ok()?;
        has_non_empty_json_str(vault.access_token).then_some(Self { label: None })
    }

    /// Reads a Pushover subscription connection backed by a valid vault handle
    /// carrying `integration == "pushover"` and a non-empty `user_key`, without
    /// allocating the key onto the heap.
    pub(super) fn from_pushover(bytes: &[u8]) -> Option<Self> {
        let vault: PushoverVault<'_> = serde_json::from_slice(bytes).ok()?;
        (vault.integration.as_deref() == Some(Provider::Pushover.id())
            && has_non_empty_json_str(vault.user_key))
        .then_some(Self { label: None })
    }

    /// Reads public metadata from `connector.installs.metadata` first, falling
    /// back to vault handle labels when no install row exists.
    pub(super) fn from_bytes_with_metadata(
        provider: Provider,
        bytes: &[u8],
        install_metadata: Option<&Value>,
    ) -> Option<Self> {
        let metadata: Metadata<'_> = serde_json::from_slice(bytes).ok()?;
        (metadata.integration.as_deref() == Some(provider.id())).then(|| {
            let install_label =
                install_metadata.and_then(|meta| label_from_install(provider, meta));
            let vault_label = metadata
                .label
                .and_then(|label| serde_json::from_str::<String>(label.get()).ok())
                .filter(|label| !label.is_empty());
            Self {
                label: install_label.or(vault_label),
            }
        })
    }
}

impl Grants {
    /// Landed handles and their public labels, combining `connector.installs`,
    /// `connector.mcp_servers`, and one batched vault read.
    ///
    /// # Errors
    /// Reports a failed workspace read or envelope open.
    pub async fn connections(&self, workspace: &Uuid7) -> Result<BTreeMap<Provider, Connection>> {
        let providers =
            crate::registry::catalogue::providers_on(self.database.acquire().await?.as_mut())
                .await?;
        self.connections_for(workspace, &providers).await
    }

    pub(crate) async fn connections_for(
        &self,
        workspace: &Uuid7,
        providers: &[Provider],
    ) -> Result<BTreeMap<Provider, Connection>> {
        let names = providers
            .iter()
            .map(|provider| SecretName::parse(provider.grant_key()))
            .collect::<afd_vault::Result<Vec<_>>>()?;
        let mut connection = self.database.acquire().await?;
        let installs: BTreeMap<String, Value> = workspace_installs_on(&mut connection, workspace)
            .await?
            .into_iter()
            .map(|row| (row.provider, row.metadata))
            .collect();
        let hosted_mcp = hosted_mcp_slugs_on(&mut connection, workspace, providers).await?;
        let opened = self
            .vault
            .load_many_on_with_kind(&mut connection, workspace, &names)
            .await?;
        drop(connection);
        Ok(providers
            .iter()
            .filter_map(|provider| {
                let entry = opened.get(provider.grant_key())?;
                if entry.kind != Kind::Connection {
                    return None;
                }
                let bytes = entry.bytes.expose();
                let conn = if *provider == Provider::Slack {
                    installs
                        .get(provider.id())
                        .and_then(|meta| Connection::from_slack(bytes, meta))
                } else if *provider == Provider::Pushover {
                    Connection::from_pushover(bytes)
                } else if provider.mcp_resource().is_some() {
                    hosted_mcp
                        .contains(provider.id())
                        .then(|| Connection::from_hosted_mcp(bytes))
                        .flatten()
                } else {
                    Connection::from_bytes_with_metadata(
                        *provider,
                        bytes,
                        installs.get(provider.id()),
                    )
                }?;
                Some((*provider, conn))
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::Connection;
    use crate::Provider;
    use serde_json::json;

    #[test]
    fn only_the_matching_connector_marker_identifies_a_brokered_connection() {
        for bytes in [
            b"{}".as_slice(),
            br#"{"integration":"jira","label":"Other"}"#,
            br#"{"integration":true}"#,
            b"null",
            b"not-json",
        ] {
            assert_eq!(
                Connection::from_bytes_with_metadata(Provider::Linear, bytes, None),
                None
            );
        }
        assert_eq!(
            Connection::from_bytes_with_metadata(
                Provider::Jira,
                br#"{"integration":"jira","refresh_token":"hidden"}"#,
                Some(&json!({"label": "Acme Site"}))
            ),
            Some(Connection {
                label: Some("Acme Site".into())
            })
        );
        assert_eq!(
            Connection::from_bytes_with_metadata(
                Provider::Linear,
                br#"{"integration":"linear","label":"Linear Fallback"}"#,
                None
            ),
            Some(Connection {
                label: Some("Linear Fallback".into())
            })
        );
    }

    #[test]
    fn slack_connections_read_public_labels_from_install_metadata() {
        let vault = br#"{"bot_token":"xoxb-hidden"}"#;
        let meta = json!({"team_name": "Support Desk", "bot_user_id": "U1"});
        assert_eq!(
            Connection::from_slack(vault, &meta),
            Some(Connection {
                label: Some("Support Desk".into())
            })
        );
        assert_eq!(Connection::from_slack(b"not-json", &meta), None);
        assert_eq!(
            Connection::from_slack(vault, &json!({"team_name": ""})),
            Some(Connection { label: None })
        );
    }

    #[test]
    fn hosted_mcp_connections_require_access_token_without_integration_marker() {
        assert_eq!(
            Connection::from_hosted_mcp(br#"{"access_token":"tok"}"#),
            Some(Connection { label: None })
        );
        assert_eq!(Connection::from_hosted_mcp(br"{}"), None);
    }

    #[test]
    fn pushover_connections_require_integration_marker_and_non_empty_user_key() {
        assert_eq!(
            Connection::from_pushover(br#"{"integration":"pushover","user_key":"u123"}"#),
            Some(Connection { label: None })
        );
        assert_eq!(
            Connection::from_pushover(br#"{"integration":"pushover","user_key":""}"#),
            None
        );
        assert_eq!(
            Connection::from_pushover(br#"{"integration":"pushover"}"#),
            None
        );
        assert_eq!(
            Connection::from_pushover(br#"{"integration":"slack","user_key":"u123"}"#),
            None
        );
    }
}
