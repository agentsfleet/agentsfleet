//! Proactive fleet output destination: setting/clearing it from a held run
//! (`PUT /v1/runners/me/runs/{run_id}/output`) and checking the `NO_ACTION`
//! quiet marker on turn settlement.

use af_wire::output_verb::{OUTPUT_PROVIDERS, OutputMode, SetOutputRequest};
use afd_db::Precondition as _;
use sqlx::Connection as _;

use crate::error::{Result, query, rejected, stale_fence};
use crate::run::access::provider_connected;
use crate::run::pull::RunService;
use crate::run::standing::Standing;
use crate::run::write_fence::WriteFence;

const CONTEXT: &str = "set fleet output destination";
const EVENT_OUTPUT_CHANGED: &str = "fleet_output_changed";
const UPDATE_OUTPUT: &str = "\
UPDATE fleet.fleets \
   SET output_provider = $3, output_address = $4, output_mode = $5, \
       resource_version = resource_version + 1, updated_at = now() \
 WHERE id = $1 AND workspace_id = $2";

/// Stored fleet output destination after a run updates or clears it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetOutput {
    /// Connected output provider slug, or `None` when cleared.
    pub provider: Option<String>,
    /// Provider-specific destination address, or `None` when cleared.
    pub address: Option<String>,
    /// Delivery cadence, or `None` when cleared.
    pub mode: Option<OutputMode>,
}

/// Whether `answer` begins with the `NO_ACTION` quiet marker (or is empty) so
/// a `quiet_ok` proactive fleet skips outbound delivery while settling normally.
#[must_use]
pub fn is_quiet_no_action(answer: &str) -> bool {
    let trimmed = answer.trim();
    if trimmed.is_empty() {
        return true;
    }
    let Some(rest) = trimmed.strip_prefix("NO_ACTION") else {
        return false;
    };
    rest.is_empty()
        || rest.starts_with(|ch: char| ch.is_whitespace() || matches!(ch, ':' | '-' | '—' | '.'))
}

impl RunService {
    /// Sets or clears the run's fleet's proactive output destination under the
    /// run's write fence.
    ///
    /// # Errors
    /// Refuses an unpaired provider/address, an unsupported or unconnected
    /// provider (naming Integrations), a stale fence, and datastore failures.
    pub async fn set_output(
        &self,
        standing: &Standing,
        request: &SetOutputRequest<'_>,
        guard: &WriteFence,
    ) -> Result<FleetOutput> {
        let next = validate_request(request)?;
        let mut connection = self.runs.pool().acquire().await?;
        if let Some(provider) = next.provider.as_deref()
            && !provider_connected(&mut connection, &standing.workspace_id, provider).await?
        {
            return Err(rejected(
                "That provider is not connected in this workspace; connect it in Integrations first",
            ));
        }
        let mut tx = connection.begin().await.map_err(query(CONTEXT))?;
        if !guard.holds(&mut tx).await.map_err(query(CONTEXT))? {
            return Err(stale_fence());
        }
        sqlx::query(UPDATE_OUTPUT)
            .bind(&standing.fleet_id)
            .bind(&standing.workspace_id)
            .bind(next.provider.as_deref())
            .bind(next.address.as_deref())
            .bind(next.mode.map(OutputMode::as_str))
            .execute(&mut *tx)
            .await
            .map_err(query(CONTEXT))?;
        tx.commit().await.map_err(query(CONTEXT))?;
        tracing::info!(
            event = EVENT_OUTPUT_CHANGED,
            workspace_id = standing.workspace_id.as_str(),
            fleet_id = standing.fleet_id.as_str(),
            provider = next.provider.as_deref().unwrap_or("none"),
            mode = next.mode.map_or("none", OutputMode::as_str),
        );
        Ok(next)
    }
}

fn validate_request(request: &SetOutputRequest<'_>) -> Result<FleetOutput> {
    let provider = request
        .provider
        .as_deref()
        .map(|raw| raw.trim().to_ascii_lowercase());
    let address = request.address.as_deref().map(|raw| raw.trim().to_owned());
    match (provider, address) {
        (None, None) => {
            if request.mode.is_some() {
                return Err(rejected(
                    "mode cannot be set when clearing provider and address",
                ));
            }
            Ok(FleetOutput {
                provider: None,
                address: None,
                mode: None,
            })
        }
        (Some(provider), Some(address)) => {
            if provider.is_empty() || !OUTPUT_PROVIDERS.contains(&provider.as_str()) {
                return Err(rejected(
                    "provider must be one of slack, github, linear, jira, or zoho",
                ));
            }
            if address.is_empty() || address.contains('\0') {
                return Err(rejected(
                    "address must be a non-empty string with no NUL characters",
                ));
            }
            if provider == "slack" && afd_connector::slack::Destination::parse(&address).is_none() {
                return Err(rejected(
                    "Slack output requires a channel ID or thread address",
                ));
            }
            Ok(FleetOutput {
                provider: Some(provider),
                address: Some(address),
                mode: Some(request.mode.unwrap_or(OutputMode::Always)),
            })
        }
        _ => Err(rejected(
            "provider and address must be set or cleared together",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::is_quiet_no_action;

    #[test]
    fn quiet_no_action_matches_marker_and_rejects_substantive_reports() {
        assert!(is_quiet_no_action(""));
        assert!(is_quiet_no_action("   \n"));
        assert!(is_quiet_no_action("NO_ACTION"));
        assert!(is_quiet_no_action("  NO_ACTION\nAll checks green."));
        assert!(is_quiet_no_action("NO_ACTION: nothing changed"));
        assert!(is_quiet_no_action("NO_ACTION — quiet run"));
        assert!(!is_quiet_no_action("NO_ACTION_REQUIRED is not the token"));
        assert!(!is_quiet_no_action("CI failed on main (commit abc123)."));
    }
}
