//! A run requesting access to a host, a workspace secret, or an integration.
//!
//! The run must be live and hold its fleet at the fence it presents. The name
//! is a workspace vault entry; its stored shape decides the grant's kind, as
//! the run's policy routes it (`afd_credential::secrets`): an on-demand handle
//! is an integration, anything else a secret. A GitHub request names the scope
//! it wants, read by the one scope parser. A request the approved grant already
//! covers answers at once; any other sets the grant pending with the asked
//! scope and raises a card carrying the run's turn, and the run then ends
//! waiting. The workspace's connection answers the card at once for a
//! connected integration on a turn no fleet started; a person answers any
//! other.

use af_core::id::Uuid7;
use af_wire::access_verb::AccessRequest;
use afd_approval::{GrantKind, Requested, Wanted};
use jiff::Timestamp;
use serde_json::Value;
use sqlx::PgConnection;

use crate::error::{Result, query, rejected};
use crate::run::pull::RunService;
use crate::run::standing::Standing;

mod asked;

/// Whether a workspace connected a provider's account.
///
/// `$1` workspace, `$2` provider.
pub(crate) const PROVIDER_CONNECTED: &str = include_str!("provider_connected.sql");

/// The field of a static secret naming the one host it is sent to.
const FIELD_HOST: &str = "host";

/// Why a secret could not be asked for.
const DETAIL_HOST_UNREAD: &str = "the secret's host field names no host a request could reach";

/// What an access request did, and the channel the grant reaches a run
/// through, which the request's report names.
#[derive(Debug)]
pub struct AccessAsked {
    /// The fleet the run runs, which the grant is for.
    pub fleet: Uuid7,
    /// What the request did: raised a card, found one open, or was covered.
    pub requested: Requested,
    /// Whether the grant is a secret or an integration.
    pub kind: GrantKind,
    /// Whether the workspace's own connection already resolved the raised card.
    pub approved_by_connection: bool,
}

/// What one request asks for, once checked.
struct Asked {
    kind: GrantKind,
    scope: Option<String>,
    /// Whether the workspace's own connection may answer the card: an
    /// integration the workspace connected.
    connected: bool,
}

impl RunService {
    /// Asks for `request.name` on behalf of the run, or answers that the
    /// approved grant already covers it.
    ///
    /// # Errors
    /// Refuses a run that is not this runner's live holder at the presented
    /// fence; a name the vault does not hold (`UZ-AGT-022`); an integration
    /// the workspace has not connected (`UZ-AGT-023`); a GitHub request with
    /// no scope or one the parser refuses, and a scope on any other name; a
    /// secret whose host no request could reach. Reports datastore failures.
    /// Every refusal writes no grant and raises no card.
    pub async fn request_access(
        &self,
        runner_id: &Uuid7,
        run_id: Uuid7,
        request: &garde::Valid<AccessRequest<'_>>,
        now: Timestamp,
    ) -> Result<AccessAsked> {
        let standing = self
            .standing(runner_id, run_id, request.fencing_token)
            .await?;
        let (name, asked, fleet_origin) = self.resolve_access_target(&standing, request).await?;
        let connection_consent =
            asked.connected && self.runs.approvals().is_some() && !fleet_origin;
        let requested = self
            .grants
            .request(
                &standing.workspace_id,
                &standing.fleet_id,
                Wanted {
                    name,
                    kind: asked.kind,
                    scope: asked.scope.as_deref(),
                    redirect: request.evidence.as_ref(),
                    turn: &standing.turn_id,
                    call: request.call_number.map(|number| (&standing.run_id, number)),
                    connection_consent,
                },
                now,
            )
            .await?;
        let approved_by_connection = if connection_consent {
            match self
                .approve_by_connection(&standing, name, &requested)
                .await
            {
                Ok(approved) => approved,
                Err(error) => {
                    if matches!(requested, Requested::Raised { .. }) {
                        afd_cron::TimerStore::publish_wake(&self.runs.streams()).await;
                    }
                    return Err(error);
                }
            }
        } else {
            false
        };
        if !approved_by_connection
            && matches!(
                requested,
                Requested::Raised { .. }
                    | Requested::Pending {
                        retry_action: Some(_),
                        ..
                    }
            )
        {
            afd_cron::TimerStore::publish_wake(&self.runs.streams()).await;
        }
        Ok(AccessAsked {
            fleet: standing.fleet_id,
            requested,
            kind: asked.kind,
            approved_by_connection,
        })
    }

    async fn resolve_access_target<'a>(
        &self,
        standing: &Standing,
        request: &'a AccessRequest<'a>,
    ) -> Result<(&'a str, Asked, bool)> {
        match (&request.host, &request.name) {
            (Some(host), None) => Ok((
                host.as_str(),
                Asked {
                    kind: GrantKind::Host,
                    scope: None,
                    connected: false,
                },
                false,
            )),
            (None, Some(name)) => {
                // One connection serves every read before the ask so name/scope
                // refusals outrank an origin-turn datastore error.
                let mut connection = self.runs.pool().acquire().await?;
                let asked = self
                    .asked(&mut connection, standing, name, request.scope.as_ref())
                    .await?;
                let fleet_origin = self
                    .fleet_origin_for_consent(&mut connection, standing)
                    .await?;
                Ok((name.as_ref(), asked, fleet_origin))
            }
            _ => Err(rejected("provide one credential name or one host")),
        }
    }

    /// Resolves `is_fleet_origin` only when connection consent is wired, so
    /// deployments without an approval queue skip the origin query.
    async fn fleet_origin_for_consent(
        &self,
        connection: &mut PgConnection,
        standing: &Standing,
    ) -> Result<bool> {
        if self.runs.approvals().is_none() {
            return Ok(false);
        }
        Self::is_fleet_origin(connection, standing).await
    }

    /// Whether this run's turn — or the turn its `QuestionAnswer` continuation
    /// chain resumed — was started by another fleet.
    async fn is_fleet_origin(connection: &mut PgConnection, standing: &Standing) -> Result<bool> {
        if afd_turns::view::is_fleet_actor(&standing.actor) {
            return Ok(true);
        }
        Ok(crate::run::origin::load(
            connection,
            &standing.turn_id,
            &standing.fleet_id,
            &standing.workspace_id,
        )
        .await?
        .is_some_and(|origin| origin.is_fleet()))
    }

    /// Answers the card a connected integration's request raised, as the
    /// workspace's connection: the person consented when they connected it,
    /// so asking them again adds nothing. The answer goes through
    /// `Inbox::resolve_by_connection`, which re-checks under lock that no
    /// person revoked the grant in the meantime and repairs any missing
    /// continuation turn on a retry after a transient failure.
    async fn approve_by_connection(
        &self,
        standing: &Standing,
        name: &str,
        requested: &Requested,
    ) -> Result<bool> {
        let Some(approvals) = self.runs.approvals() else {
            return Ok(false);
        };
        let action = match requested {
            Requested::Raised {
                action,
                reopened_revoked: false,
                ..
            }
            | Requested::Pending {
                retry_action: Some(action),
                ..
            } => action,
            Requested::Covered {
                approved_on_turn: Some(approval),
                ..
            } => &approval.action,
            _ => return Ok(false),
        };
        let by = format!("connection:{name}");
        let resolved = approvals
            .resolve_by_connection(action.as_str(), &by, standing.fleet_id.as_str())
            .await?;
        let (event, fleet_id) = (&"access_approved_by_connection", standing.fleet_id.as_str());
        tracing::info!(event, fleet_id, connection = name, resolved);
        Ok(resolved)
    }
}

/// Refuses a static secret whose `host` names no host a request could reach.
/// A secret with no `host` is sent nowhere on a restricted fleet, which is not
/// a reason to refuse asking for it.
fn readable_host(stored: &Value) -> Result<()> {
    stored.get(FIELD_HOST).map_or_else(
        || Ok(()),
        |host| {
            host.as_str()
                .and_then(af_egress::allowlist_host)
                .map(drop)
                .ok_or_else(|| rejected(DETAIL_HOST_UNREAD))
        },
    )
}

/// Whether `workspace` connected `provider`, on the caller's connection.
///
/// # Errors
/// Reports a statement that would not run.
pub(crate) async fn provider_connected(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    provider: &str,
) -> Result<bool> {
    sqlx::query_scalar(PROVIDER_CONNECTED)
        .bind(workspace)
        .bind(provider)
        .fetch_one(connection)
        .await
        .map_err(query("read whether the workspace connected a provider"))
}

#[cfg(test)]
mod tests;
