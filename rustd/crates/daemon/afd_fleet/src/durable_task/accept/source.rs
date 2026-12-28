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
#[expect(
    clippy::expect_used,
    reason = "test: an unmet precondition should fail the test loudly"
)]
mod tests {
    use afd_turns::Producer;

    use super::{Source, check_start};

    fn steer_from(actor: &str) -> Source {
        Source {
            actor: actor.to_owned(),
            producer: Producer::Steer.as_str().to_owned(),
            slack_person_allowed: false,
            request_json: r#"{"message":"fix it"}"#.to_owned(),
            reply_provider: None,
            reply_address: None,
            input_run_id: None,
            input_fence: None,
            interpreted: false,
        }
    }

    /// A fleet's steer carries the steer producer, and still
    /// cannot start a durable task, which only a person's message or task
    /// report may.
    #[test]
    fn check_start_refuses_a_fleet_actor() {
        let fleet = steer_from("fleet:0190d5c2-7e1a-7000-8000-00000000f001");
        let refused = check_start(&fleet).expect_err("a fleet's steer is not a person's");
        assert_eq!(
            refused.code(),
            af_core::error_code::DURABLE_TASK_INPUT_AMBIGUOUS,
            "the refusal is the disallowed-source one"
        );
        check_start(&steer_from("steer:user_2abc")).expect("a person's steer may start a task");
        let report = Source {
            producer: Producer::DurableTaskReport.as_str().to_owned(),
            ..steer_from("durable_task:0190d5c2-7e1a-7000-8000-00000000f001")
        };
        check_start(&report).expect("a task stop report may start or steer a task");
    }

    fn mention(allowed: bool, request_json: &str) -> Source {
        Source {
            producer: Producer::SlackMention.as_str().to_owned(),
            slack_person_allowed: allowed,
            request_json: request_json.to_owned(),
            ..steer_from("slack:T0001:U0001")
        }
    }

    // Value: protects=a Slack mention starts a durable task only when the
    // workspace allows that person; fails_when=the mention arm accepts every
    // mention or refuses every one; why_new=the Slack arm of the human check had
    // no case; seam=the source check every task acceptance runs.
    #[test]
    fn a_slack_mention_counts_as_human_only_for_an_allowed_person() {
        let body = r#"{"human_message":"rerun the flaky check"}"#;
        check_start(&mention(true, body)).expect("an allowed person's mention is human");
        let refused = check_start(&mention(false, body))
            .expect_err("a mention from a person the workspace has not allowed is refused");
        assert_eq!(
            refused.code(),
            af_core::error_code::DURABLE_TASK_INPUT_AMBIGUOUS
        );
    }

    // Value: protects=a Slack mention's task text is the person's own message,
    // and a body without one is a fault, not an empty goal; fails_when=the
    // mention body is read as a steer's `message` or a malformed body reads as
    // empty text; why_new=the Slack arm of the message reader had no case;
    // seam=the reader acceptance and the input page both call.
    #[test]
    fn a_slack_mention_reads_its_human_message_and_refuses_a_body_without_one() {
        let source = mention(true, r#"{"human_message":"Préserve the café title 🦉"}"#);
        assert_eq!(
            source.message().expect("a mention carries its message"),
            "Préserve the café title 🦉"
        );
        for body in [r#"{"message":"a steer's field"}"#, "not json", ""] {
            let unreadable = mention(true, body)
                .message()
                .expect_err("a mention body without its human message is refused");
            assert_eq!(
                unreadable.code(),
                af_core::error_code::INTERNAL_DB_QUERY,
                "{body:?}"
            );
        }
        assert_eq!(
            steer_from("steer:user_2abc")
                .message()
                .expect("a steer reads its message"),
            "fix it"
        );
    }

    // Value: protects=server-derived task_source uses Slack's human_message
    // UTF-8 byte length (not the longer composed message text) and returns None
    // for fleet or disallowed actors; fails_when=composed length is measured or
    // non-human actors receive a task_source; seam=human_task_source.
    #[test]
    fn human_task_source_uses_slack_human_message_bytes_and_refuses_non_human() {
        let id =
            af_core::id::Uuid7::parse("01960000-0000-7000-8000-000000000001").expect("valid uuid");
        let mention_body =
            r#"{"message":"[Slack #ops] <@U1>: fix PR #11","human_message":"fix PR #11"}"#;
        let slack_source = super::human_task_source(
            &id,
            "slack:T0001:U0001",
            Producer::SlackMention.as_str(),
            true,
            mention_body,
        )
        .expect("allowed Slack mention yields task_source");
        assert_eq!(slack_source.turn_id, id.as_str());
        assert_eq!(slack_source.bytes, "fix PR #11".len());

        assert!(
            super::human_task_source(
                &id,
                "slack:T0001:U0001",
                Producer::SlackMention.as_str(),
                false,
                mention_body,
            )
            .is_none()
        );
        assert!(
            super::human_task_source(
                &id,
                "fleet:other-fleet",
                Producer::Steer.as_str(),
                false,
                r#"{"message":"fix PR #11"}"#,
            )
            .is_none()
        );
    }

    #[test]
    fn should_admit_webhook_cron_and_github_app_as_task_sources() {
        for (producer, actor) in [
            (Producer::Webhook, "webhook:sentry"),
            (Producer::ScheduleFire, "schedule:nightly"),
            (Producer::TimerFire, "timer:followup"),
            (Producer::WebhookApp, "github:pull_request"),
        ] {
            let source = Source {
                producer: producer.as_str().to_owned(),
                ..steer_from(actor)
            };
            super::check(
                &source,
                [super::DurableTaskInputAction::NewWork].into_iter(),
            )
            .expect("event can start work");
            let refused = super::check(&source, [super::DurableTaskInputAction::Steer].into_iter())
                .expect_err("event cannot steer");
            assert_eq!(
                refused.code(),
                af_core::error_code::DURABLE_TASK_INPUT_AMBIGUOUS
            );
        }
    }
}
