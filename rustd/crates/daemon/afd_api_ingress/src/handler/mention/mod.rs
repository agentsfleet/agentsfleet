//! A verified chat mention or direct message: parsed, filtered, resolved,
//! routed and admitted (`M269_002` §3).
//!
//! Split from `events.rs`, which keeps the wall and the handshake. Everything
//! here runs on a body [`super::webhook::verified_connector_events`] already
//! proved, and every outcome is a 200 — a drop with its reason, or the event
//! the mention woke — except a datastore that would not answer, which is a 503
//! so the provider retries.

use af_core::id::Uuid7;
use afd_api_wire::ingress::Accepted;
use afd_connector::Provider;
use afd_connector::grant::BotIdentity;
use afd_connector::slack::Thread;
use afd_ingress::slack::{Route, route};

use super::events::REASON_UNREADABLE;
use crate::handler::Refusal;
use crate::services::{
    IngressPlane, MentionIngress as _, WebhookDelivery as _, WorkspaceConnectors as _,
};

mod admit;
mod notice;
mod parse;

use self::admit::Routed;
pub(super) use self::parse::{Asked, Parsed, parse, without_bot_mention};

/// Why a mention was dropped, named once each (RULE UFS).
pub(super) const REASON_BOT_MESSAGE: &str = "bot_message";
/// See [`REASON_BOT_MESSAGE`].
pub(super) const REASON_TEAM_NOT_MAPPED: &str = "team_not_mapped";
/// The grant recorded no bot user id, so the bot's own replies cannot be told
/// from anyone else's; admitting them would loop, so every mention is dropped.
pub(super) const REASON_BOT_USER_UNKNOWN: &str = "bot_user_unknown";
/// No saved fleet is configured for this channel.
pub(super) const REASON_CHANNEL_NOT_CONFIGURED: &str = "channel_not_configured";
/// No active fleet in the channel can carry a notice.
pub(super) const REASON_NO_ACTIVE_CARRIER: &str = "no_active_notice_carrier";

/// The event a datastore failure on this path is refused under.
const EVENT_MENTION: &str = "slack_mention_failed";
/// The event a mention dropped for a grant with no bot user id is logged under.
const EVENT_BOT_USER_UNKNOWN: &str = "slack_mention_bot_user_unknown";
/// The event a mention that was admitted or answered with a notice is logged under.
const EVENT_ROUTED: &str = "slack_mention_routed";
/// The detail a body this daemon could not serialise is refused with.
const DETAIL_UNSERIALISABLE: &str = "The mention could not be recorded.";

/// The refusal for a body this daemon could not serialise.
fn unserialisable() -> Refusal {
    Refusal::coded(
        af_core::error_code::INTERNAL_OPERATION_FAILED,
        DETAIL_UNSERIALISABLE,
    )
}

/// `thread` as the delivery row records it.
fn address(thread: &Thread) -> Result<String, Refusal> {
    thread.address().map_err(|_unserialisable| unserialisable())
}

/// What admitting a parsed mention came to.
#[derive(Debug)]
pub(super) enum Outcome {
    /// The event the mention woke.
    Accepted(Accepted<'static>),
    /// Acknowledged and dropped, with the reason.
    Dropped(&'static str),
}

/// Resolves, routes and admits one parsed mention or direct message.
///
/// # Errors
/// A datastore that would not answer at any step, as the 503 a provider retries.
pub(super) async fn admit<D: IngressPlane>(
    services: &D,
    provider: Provider,
    asked: &Asked,
) -> Result<Outcome, Refusal> {
    let Some((workspace, identity)) = answerer(services, provider, &asked.team_id).await? else {
        return Ok(Outcome::Dropped(REASON_TEAM_NOT_MAPPED));
    };
    if let Some(reason) = spoken_by_us(&workspace, &identity, &asked.user) {
        return Ok(Outcome::Dropped(reason));
    }

    let subscribers = if asked.channel.is_direct_message() {
        services
            .ingress()
            .workspace_active_fleets(&workspace)
            .await
            .map_err(Refusal::at(EVENT_MENTION))?
    } else {
        let channel_subs = services
            .ingress()
            .mention_subscribers(&workspace, provider.id(), &asked.channel)
            .await
            .map_err(Refusal::at(EVENT_MENTION))?;
        if channel_subs.iter().any(|sub| sub.runnable) {
            channel_subs
        } else {
            let active = services
                .ingress()
                .workspace_active_fleets(&workspace)
                .await
                .map_err(Refusal::at(EVENT_MENTION))?;
            if active.is_empty() {
                channel_subs
            } else {
                let mut combined = channel_subs;
                combined.extend(active);
                combined
            }
        }
    };

    let routed = route(&subscribers, without_bot_mention(&asked.text));
    let verdict = routed.verdict();
    let (fleet, message) = match routed {
        Route::Addressed { fleet, message } | Route::Sole { fleet, message } => (fleet, message),
        Route::Unconfigured => {
            if !asked.channel.is_direct_message() {
                send_unconfigured_hint(services, &workspace, &identity, asked).await;
            }
            return Ok(Outcome::Dropped(REASON_CHANNEL_NOT_CONFIGURED));
        }
        Route::Notice(notice) => {
            return notice::owe(services, provider, &workspace, asked, &notice, &subscribers).await;
        }
    };
    admit::routed(
        services,
        provider,
        Routed {
            workspace: &workspace,
            asked,
            token: &identity.token,
            fleet,
            message,
            verdict,
        },
    )
    .await
}

/// Formats the ephemeral hint for an unconfigured channel, degrading to `None`
/// on database errors (logged once) or when the workspace has no active fleets.
fn format_unconfigured_hint<E: af_core::error_code::Coded>(
    active: Result<Vec<afd_ingress::slack::Subscriber>, E>,
) -> Option<String> {
    let active = match active {
        Ok(active) => active,
        Err(error) => {
            let af_core::error_code::Logged { error_code, reason } = error.logged();
            let event = "slack_unconfigured_hint_lookup_failed";
            tracing::warn!(event, error_code, reason);
            return None;
        }
    };
    if active.is_empty() {
        return None;
    }
    let names = active
        .iter()
        .map(|fleet| fleet.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!(
        "No fleet is subscribed to this channel yet. Active fleets in this workspace: {names}. \
         Subscribe one to this channel or send me a direct message."
    ))
}

/// Sends a best-effort Slack ephemeral hint naming active workspace fleets when
/// someone mentions the bot in an unconfigured channel.
async fn send_unconfigured_hint<D: IngressPlane>(
    services: &D,
    workspace: &Uuid7,
    identity: &BotIdentity,
    asked: &Asked,
) {
    let Some(hint) =
        format_unconfigured_hint(services.ingress().workspace_active_fleets(workspace).await)
    else {
        return;
    };
    services
        .connectors()
        .post_slack_ephemeral(&identity.token, asked.channel.as_str(), &asked.user, &hint)
        .await;
}

/// The drop reason for a mention `user` made, judged against the bot the
/// workspace's grant speaks as, or `None` when someone else asked.
pub(super) fn spoken_by_us(
    workspace: &Uuid7,
    identity: &BotIdentity,
    user: &str,
) -> Option<&'static str> {
    let Some(bot) = identity.user_id.as_deref() else {
        let workspace_id = workspace.as_str();
        {
            let event = &EVENT_BOT_USER_UNKNOWN;
            tracing::warn!(workspace_id, event);
        };
        return Some(REASON_BOT_USER_UNKNOWN);
    };
    (bot == user).then_some(REASON_BOT_MESSAGE)
}

/// The workspace `team` is installed in and the bot that answers there.
async fn answerer<D: IngressPlane>(
    services: &D,
    provider: Provider,
    team: &str,
) -> Result<Option<(Uuid7, BotIdentity)>, Refusal> {
    let Some(workspace) = services
        .ingress()
        .installation_workspace(provider.id(), team)
        .await
        .map_err(Refusal::at(EVENT_MENTION))?
    else {
        return Ok(None);
    };
    let identity = services
        .connectors()
        .bot_identity(&workspace, provider)
        .await
        .map_err(Refusal::at(EVENT_MENTION))?;
    Ok(identity.map(|identity| (workspace, identity)))
}

#[cfg(test)]
mod tests;
