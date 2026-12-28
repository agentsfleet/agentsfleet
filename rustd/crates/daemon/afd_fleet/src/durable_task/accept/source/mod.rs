//! Source identity is proved from native turns, never model prose.

use af_core::id::Uuid7;
use af_wire::durable_task::DurableTaskInputAction;
use afd_turns::Producer;
use sqlx::PgConnection;

use super::super::{DurableTaskRefusal, DurableTaskRun, PreparedPlan, guard::RunRow, sql};
use crate::error::{Result, query};

#[derive(sqlx::FromRow)]
pub(in crate::durable_task) struct Source {
    pub(super) actor: String,
    pub(super) producer: String,
    slack_person_allowed: bool,
    pub(in crate::durable_task) request_json: String,
    pub(super) reply_provider: Option<String>,
    pub(super) reply_address: Option<String>,
    input_run_id: Option<Uuid7>,
    input_fence: Option<i64>,
    pub(super) interpreted: bool,
}

pub(in crate::durable_task) async fn lock(
    connection: &mut PgConnection,
    run: DurableTaskRun<'_>,
    current: &RunRow,
    plan: &PreparedPlan,
) -> Result<Source> {
    let source = fetch(connection, current, &plan.source_turn_id, sql::LOCK_SOURCE).await?;
    check_assignment(&source, run, current, &plan.source_turn_id)?;
    Ok(source)
}

/// Reads a source turn without taking `FOR UPDATE`; used by read-only verbs
/// (input reads already guarded by `replay_run`, and decision reservation
/// pre-reads before its locking statement).
pub(in crate::durable_task) async fn read(
    connection: &mut PgConnection,
    current: &RunRow,
    turn: &Uuid7,
) -> Result<Source> {
    fetch(
        connection,
        current,
        turn,
        super::super::decision::READ_SOURCE,
    )
    .await
}

async fn fetch(
    connection: &mut PgConnection,
    current: &RunRow,
    turn: &Uuid7,
    statement: &'static str,
) -> Result<Source> {
    let source: Source = sqlx::query_as(statement)
        .bind(turn)
        .bind(&current.fleet_id)
        .bind(&current.workspace_id)
        .bind(afd_app::Provider::Slack.id())
        .bind(afd_app::slack::PERSON_ACTOR_PATTERN)
        .bind(afd_app::slack::PERSON_ACTOR_SEPARATOR)
        .bind(&current.source_turn_id)
        .bind(af_core::turn::status::WAITING)
        .fetch_optional(connection)
        .await
        .map_err(query("read durable task source"))?
        .ok_or(DurableTaskRefusal::NotFound)?;
    Ok(source)
}

pub(in crate::durable_task) fn check_assignment(
    source: &Source,
    run: DurableTaskRun<'_>,
    current: &RunRow,
    turn: &Uuid7,
) -> Result<()> {
    let owns_assignment = source.input_run_id.as_ref() == Some(run.run_id)
        && source.input_fence == Some(current.fence);
    if turn.as_str() != current.source_turn_id && !owns_assignment {
        return Err(DurableTaskRefusal::StaleState.into());
    }
    Ok(())
}

pub(super) fn is_event_source(producer: &str) -> bool {
    producer == Producer::Webhook.as_str()
        || producer == Producer::WebhookApp.as_str()
        || producer == Producer::ScheduleFire.as_str()
        || producer == Producer::TimerFire.as_str()
}

fn is_human_or_report(actor: &str, producer: &str, slack_person_allowed: bool) -> bool {
    if producer == Producer::DurableTaskReport.as_str() {
        return true;
    }
    if producer == Producer::SlackMention.as_str() {
        return slack_person_allowed;
    }
    producer == Producer::Steer.as_str()
        && afd_turns::view::is_steer_actor(actor)
        && actor != afd_turns::view::ACTOR_MACHINE
}

pub(in crate::durable_task) fn check_start(source: &Source) -> Result<()> {
    check(source, std::iter::once(DurableTaskInputAction::NewWork))
}

/// Server-derived default `TaskSource` for a turn whose `resumes_turn_id`
/// chain starts at `id`, including event turns eligible for `task_start`.
pub(crate) fn human_task_source(
    id: &Uuid7,
    actor: &str,
    producer: &str,
    slack_person_allowed: bool,
    request_json: &str,
) -> Option<af_wire::run::TaskSource> {
    if !is_event_source(producer) && !is_human_or_report(actor, producer, slack_person_allowed) {
        return None;
    }
    let message = message_for(producer, request_json).ok()?;
    Some(af_wire::run::TaskSource {
        turn_id: id.to_string(),
        bytes: message.len(),
    })
}

pub(in crate::durable_task) fn check(
    source: &Source,
    mut actions: impl Iterator<Item = DurableTaskInputAction>,
) -> Result<()> {
    if is_human_or_report(&source.actor, &source.producer, source.slack_person_allowed)
        || (is_event_source(&source.producer)
            && actions.all(|action| action == DurableTaskInputAction::NewWork))
    {
        Ok(())
    } else {
        Err(DurableTaskRefusal::InputAmbiguous.into())
    }
}

impl Source {
    /// Builds the subset of a source turn needed by [`check_start`] and
    /// [`Self::message`] from a folded read row.
    pub(in crate::durable_task) const fn for_start_check(
        actor: String,
        producer: String,
        slack_person_allowed: bool,
        request_json: String,
    ) -> Self {
        Self {
            actor,
            producer,
            slack_person_allowed,
            request_json,
            reply_provider: None,
            reply_address: None,
            input_run_id: None,
            input_fence: None,
            interpreted: false,
        }
    }

    pub(in crate::durable_task) fn message(&self) -> Result<std::borrow::Cow<'_, str>> {
        message_for(&self.producer, &self.request_json)
    }
}

#[derive(serde::Deserialize)]
struct SlackPayload<'a> {
    #[serde(borrow)]
    human_message: std::borrow::Cow<'a, str>,
}

pub(in crate::durable_task) fn message_for<'a>(
    producer: &str,
    body: &'a str,
) -> Result<std::borrow::Cow<'a, str>> {
    if producer != Producer::SlackMention.as_str() {
        return Ok(af_wire::turn::message_of(body));
    }
    let human: SlackPayload<'_> =
        serde_json::from_str(body).map_err(af_core::json::Unreadable::from)?;
    Ok(human.human_message)
}

#[cfg(test)]
mod tests;
