//! Validation and resolution of a fleet's proactive output destination.

use af_core::id::Uuid7;
use af_wire::output_verb::{OUTPUT_PROVIDERS, OutputMode};
use afd_api_wire::fleet::PatchFleetRequest;
use afd_api_wire::mcp::NullablePatch;
use sqlx::PgConnection;

use super::{CONTEXT, read::Stored, sql};
use crate::{
    Result,
    error::{invalid, query},
};

/// Longest destination address accepted for an output route.
const ADDRESS_MAX_BYTES: usize = 512;

/// Structured product event logged whenever a fleet's output route changes.
pub(super) const EVENT_OUTPUT_CHANGED: &str = "fleet_output_changed";

/// Validated output destination ready to persist on `fleet.fleets`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ResolvedOutput {
    pub(super) provider: Option<String>,
    pub(super) address: Option<String>,
    pub(super) mode: Option<OutputMode>,
    pub(super) changed: bool,
}

/// Resolves output destination fields from `patch` against the locked `row`,
/// validating provider support, workspace connectivity, and field pairing.
pub(super) async fn resolve(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    row: &Stored,
    patch: &PatchFleetRequest,
) -> Result<ResolvedOutput> {
    if !patch.changes_output() {
        return Ok(ResolvedOutput {
            provider: row.output_provider.clone(),
            address: row.output_address.clone(),
            mode: row.output_mode()?,
            changed: false,
        });
    }
    let provider = next_provider(&patch.output_provider, row.output_provider.as_deref())?;
    let address = next_address(&patch.output_address, row.output_address.as_deref())?;
    let requested_mode = next_mode(&patch.output_mode, row.output_mode()?)?;
    match (provider, address) {
        (None, None) => {
            if matches!(patch.output_mode, NullablePatch::Set(_)) {
                return Err(invalid(
                    "output_mode cannot be set when clearing output_provider and output_address",
                ));
            }
            Ok(ResolvedOutput {
                provider: None,
                address: None,
                mode: None,
                changed: true,
            })
        }
        (Some(provider), Some(address)) => {
            if provider == "slack" && afd_connector::slack::Destination::parse(&address).is_none() {
                return Err(invalid(
                    "Slack output requires a channel ID or thread address",
                ));
            }
            ensure_provider_connected(connection, workspace, &provider).await?;
            Ok(ResolvedOutput {
                provider: Some(provider),
                address: Some(address),
                mode: Some(requested_mode.unwrap_or(OutputMode::Always)),
                changed: true,
            })
        }
        _ => Err(invalid(
            "output_provider and output_address must be set or cleared together",
        )),
    }
}

fn next_provider(patch: &NullablePatch, current: Option<&str>) -> Result<Option<String>> {
    match patch {
        NullablePatch::Absent => Ok(current.map(str::to_owned)),
        NullablePatch::Clear => Ok(None),
        NullablePatch::Set(raw) => {
            let slug = raw.trim().to_ascii_lowercase();
            if slug.is_empty() || !OUTPUT_PROVIDERS.contains(&slug.as_str()) {
                return Err(invalid(
                    "output_provider must be one of slack, github, linear, jira, or zoho",
                ));
            }
            Ok(Some(slug))
        }
    }
}

fn next_address(patch: &NullablePatch, current: Option<&str>) -> Result<Option<String>> {
    match patch {
        NullablePatch::Absent => Ok(current.map(str::to_owned)),
        NullablePatch::Clear => Ok(None),
        NullablePatch::Set(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.len() > ADDRESS_MAX_BYTES || trimmed.contains('\0') {
                return Err(invalid(
                    "output_address must be a non-empty string up to 512 bytes with no NUL characters",
                ));
            }
            Ok(Some(trimmed.to_owned()))
        }
    }
}

fn next_mode(patch: &NullablePatch, current: Option<OutputMode>) -> Result<Option<OutputMode>> {
    match patch {
        NullablePatch::Absent => Ok(current),
        NullablePatch::Clear => Ok(None),
        NullablePatch::Set(raw) => OutputMode::parse(raw.trim())
            .map(Some)
            .ok_or_else(|| invalid("output_mode must be `always` or `quiet_ok`")),
    }
}

async fn ensure_provider_connected(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    provider: &str,
) -> Result<()> {
    let connected: bool = sqlx::query_scalar(sql::PROVIDER_CONNECTED)
        .bind(workspace)
        .bind(provider)
        .fetch_one(connection)
        .await
        .map_err(query(CONTEXT))?;
    if connected {
        return Ok(());
    }
    Err(invalid(
        "That provider is not connected in this workspace; connect it in Integrations first",
    ))
}
