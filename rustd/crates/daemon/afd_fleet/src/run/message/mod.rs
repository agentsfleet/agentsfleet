//! The interim message verb: one line said in the event's thread before the
//! answer, prepared here and posted by `afd_outbound`'s posters.
//!
//! ```text
//!   proved run ──► the event's thread ──► masked text
//!        │                  │                  │
//!   stale: refuse     none: no channel      Interim
//! ```
//!
//! Every refusal is decided before the text is read, so a refused message
//! costs no vault read. The run's standing is the verb's one fence check: it
//! is read without a lock and nothing is written to the run, so a message
//! never waits on a report, a renewal or a tool-call post of its run. The
//! line's marker part is the call's own number, so a retried call names the
//! line its first attempt may have posted. A run may say as much, and as
//! often, as it likes: no count is kept, the channel refuses what it cannot
//! take, and the post answers `delivered: false`.
//!
//! # What the mask covers
//!
//! The fleet's declared static credentials, opened from the vault the way the
//! run that runs it opened them, and masked with the runner's own `Scrub`.
//! A minted token is the broker's and is never held here; the runner masks
//! those before it sends, with the guard that minted them.

mod preflight;

use af_core::id::Uuid7;
use af_secrets::{RunCredentials, Scrub};
use af_wire::message_verb::MessageRequest;
use af_wire::turn::FleetSteerBody;
use afd_app::slack::ChannelTarget;
use afd_outbound::Interim;
use afd_vault::Kind;

use self::preflight::{MessagePreflight, MessageTarget, resolve_target};
use crate::error::{Result, run_not_found};
use crate::run::deliver::ScrubberMetadata;
use crate::run::pull::RunService;
use crate::run::refusal::FleetRefusal;
use crate::run::standing::Standing;

/// Who a fleet's steer is from, and the body it stores.
///
/// The body is composed and serialized here, once, from the masked words,
/// so the stored request, the live frame and the key all read the same text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SteerSender {
    /// The text, with the sender fleet's declared static secrets masked.
    pub text: String,
    /// The sender line, a newline, then `text`: what the target reads.
    pub message: String,
    /// The stored body, `af_wire::turn::FleetSteerBody`, serialized.
    pub request_json: String,
}

impl RunService {
    /// One line for `run_id`'s thread, fenced and scrubbed, numbered by its
    /// call.
    ///
    /// # Errors
    /// Refuses a run that is not this runner's or not live, a superseded
    /// holder, and an event that recorded no thread. Reports a datastore or
    /// vault that would not answer, and a mask that could not be built — in
    /// which case nothing is posted.
    pub async fn message(
        &self,
        runner_id: &Uuid7,
        run_id: Uuid7,
        request: &MessageRequest<'_>,
        channel: Option<&ChannelTarget>,
    ) -> Result<Interim> {
        let standing = self
            .standing(runner_id, run_id, request.fencing_token)
            .await?;
        self.message_for_standing(&standing, request, channel).await
    }

    /// One line for the run `standing` already proved, scrubbed and numbered by
    /// its call.
    ///
    /// # Errors
    /// Refuses an archived fleet, an event that recorded no thread (when
    /// `channel` is `None`), a restricted vault access, or an unconnected
    /// proactive Slack provider. Reports a datastore or vault that would not
    /// answer, and a mask that could not be built — in which case nothing is
    /// posted.
    pub async fn message_for_standing(
        &self,
        standing: &Standing,
        request: &MessageRequest<'_>,
        channel: Option<&ChannelTarget>,
    ) -> Result<Interim> {
        let target = resolve_target(standing, channel)?;
        let preflight = self.load_message_preflight(standing, &target).await?;
        if preflight.restricted {
            return Err(crate::error::access_restricted());
        }
        if target.check_connection && !preflight.connected {
            return Err(FleetRefusal::ProviderNotConnected.into());
        }
        require_active_fleet(standing)?;
        let scrub = self
            .scrubber_from_metadata(
                &standing.tenant_id,
                &standing.workspace_id,
                preflight.scrubber,
            )
            .await?;
        let text = scrub.text(&request.text).into_owned();
        Ok(Interim {
            provider: target.provider,
            destination: target.destination,
            workspace_id: standing.workspace_id.clone(),
            tenant_id: standing.tenant_id.clone(),
            fleet_id: standing.fleet_id.clone(),
            turn_id: standing.turn_id.clone(),
            run_id: standing.run_id.clone(),
            text,
            part: request.call_number,
        })
    }

    async fn load_message_preflight(
        &self,
        standing: &Standing,
        target: &MessageTarget,
    ) -> Result<MessagePreflight> {
        if self.vault.uses_pool(self.runs.pool()) {
            let mut connection = self.runs.pool().acquire().await?;
            return preflight::read_on(
                &mut connection,
                &standing.fleet_id,
                &standing.tenant_id,
                &standing.workspace_id,
                target.provider.grant_key(),
                target.check_connection,
            )
            .await;
        }
        let restricted = {
            let mut connection = self.runs.pool().acquire().await?;
            crate::policy::access::is_restricted_on(
                &mut connection,
                &standing.fleet_id,
                afd_api_wire::access::namespace::VAULT,
                target.provider.grant_key(),
            )
            .await?
        };
        if restricted {
            return Ok(MessagePreflight {
                restricted: true,
                ..MessagePreflight::default()
            });
        }
        let connected = if target.check_connection {
            self.vault
                .tenant_exists_with_kind(
                    &standing.tenant_id,
                    target.provider.grant_key(),
                    Kind::Connection,
                )
                .await?
        } else {
            false
        };
        if target.check_connection && !connected {
            return Ok(MessagePreflight::default());
        }
        let scrubber = self
            .load_scrubber_metadata(&standing.tenant_id, &standing.workspace_id)
            .await?;
        Ok(MessagePreflight {
            restricted: false,
            connected,
            scrubber,
        })
    }

    /// `text` with every declared static secret of the run's fleet masked.
    ///
    /// What a message posts and what a schedule a fleet writes stores, so a
    /// secret the model echoes reaches neither a thread nor the scheduler.
    ///
    /// # Errors
    /// Refuses a fleet that is no longer active. Reports a datastore or
    /// vault that would not answer, and a mask that could not be built.
    pub async fn masked(&self, standing: &Standing, text: &str) -> Result<String> {
        require_active_fleet(standing)?;
        self.mask_with(standing, text).await
    }

    /// The sender of a fleet's steer, from the proved standing's fleet name,
    /// `text` masked as [`RunService::masked`] masks it, and the body the
    /// steer stores.
    ///
    /// # Errors
    /// As [`RunService::masked`]: a fleet no longer active is refused as
    /// a run that is not live.
    pub async fn sender(&self, standing: &Standing, text: &str) -> Result<SteerSender> {
        require_active_fleet(standing)?;
        let text = self.mask_with(standing, text).await?;
        let body = FleetSteerBody::new(
            &text,
            standing.fleet_id.as_str(),
            &standing.fleet_name,
            standing.turn_id.as_str(),
        );
        let request_json = serde_json::to_string(&body).map_err(af_core::json::Unreadable::from)?;
        let message = body.message.into_owned();
        Ok(SteerSender {
            text,
            message,
            request_json,
        })
    }

    /// `text` with all workspace `custom_secret` sign-ins and enabled organization
    /// MCP credentials masked.
    async fn mask_with(&self, standing: &Standing, text: &str) -> Result<String> {
        let scrub = self
            .workspace_scrubber(&standing.tenant_id, &standing.workspace_id)
            .await?;
        Ok(scrub.text(text).into_owned())
    }

    /// Builds one scrubber covering the fleet's active check plus every
    /// workspace `custom_secret` and enabled organization MCP credential.
    pub(super) async fn scrubber_for(&self, standing: &Standing) -> Result<Scrub> {
        require_active_fleet(standing)?;
        self.workspace_scrubber(&standing.tenant_id, &standing.workspace_id)
            .await
    }

    /// Builds a [`Scrub`] over every workspace `custom_secret` (including
    /// derived HTTP Basic base64 pairs and custom headers) and every enabled
    /// organization MCP server's inline token or hosted `access_token`.
    ///
    /// Concurrently-deleted or unplaceable rows are omitted cleanly rather than
    /// aborting scrubbing with `AGENTSFLEET_CREDENTIAL_MISSING`.
    pub(super) async fn workspace_scrubber(
        &self,
        tenant_id: &Uuid7,
        workspace_id: &Uuid7,
    ) -> Result<Scrub> {
        let metadata = self.load_scrubber_metadata(tenant_id, workspace_id).await?;
        self.scrubber_from_metadata(tenant_id, workspace_id, metadata)
            .await
    }

    async fn scrubber_from_metadata(
        &self,
        tenant_id: &Uuid7,
        workspace_id: &Uuid7,
        metadata: ScrubberMetadata,
    ) -> Result<Scrub> {
        let hosted_mcp = crate::run::deliver::hosted_mcp_allowed(&metadata.enabled_mcp);
        let workspace_names: Vec<&str> = metadata
            .workspace_names
            .iter()
            .map(String::as_str)
            .collect();
        let mut tenant_names: Vec<&str> = Vec::new();
        for server in &metadata.enabled_mcp {
            if let Some(secret) = server.secret_name.as_deref()
                && !tenant_names.contains(&secret)
            {
                tenant_names.push(secret);
            }
        }
        if workspace_names.is_empty() && tenant_names.is_empty() {
            return Ok(Scrub::of_values(std::iter::empty::<(String, &str)>())?);
        }
        let secrets = afd_credential::secrets::scrub_secrets(
            &self.vault,
            tenant_id,
            workspace_id,
            &workspace_names,
            &tenant_names,
            &hosted_mcp,
            self.broker.apps(),
        )
        .await?;
        Ok(Scrub::of_values(RunCredentials::of_map(&secrets).values())?)
    }

    async fn load_scrubber_metadata(
        &self,
        tenant_id: &Uuid7,
        workspace_id: &Uuid7,
    ) -> Result<ScrubberMetadata> {
        if self.vault.uses_pool(self.runs.pool()) {
            let mut connection = self.runs.pool().acquire().await?;
            return crate::run::deliver::read_scrubber_on(&mut connection, tenant_id, workspace_id)
                .await;
        }
        let entries = self.vault.directory().list(workspace_id).await?;
        let enabled_mcp = {
            let mut connection = self.runs.pool().acquire().await?;
            afd_app::mcp::McpServers::list_enabled_on(&mut connection, tenant_id)
                .await
                .map_err(crate::error::query("list enabled organization mcp servers"))?
        };
        let workspace_names = entries
            .into_iter()
            .filter(|entry| entry.kind() == Some(Kind::CustomSecret))
            .map(|entry| entry.name)
            .collect();
        Ok(ScrubberMetadata {
            workspace_names,
            enabled_mcp,
        })
    }
}

/// Refuses a standing whose fleet was no longer active when standing was proved.
fn require_active_fleet(standing: &Standing) -> Result<()> {
    if standing.fleet_is_active() {
        Ok(())
    } else {
        Err(run_not_found())
    }
}
