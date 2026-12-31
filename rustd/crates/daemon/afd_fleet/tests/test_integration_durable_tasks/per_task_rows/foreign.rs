//! Exercise the targeted claim for a task ID owned by another fleet.
use af_core::id::Uuid7;
use afd_fleet::run::sql::queue;
use afd_turns::Producer;

use super::{Case, conn};

pub(super) async fn verify_unclaimed(other: &Case, bogus: &Uuid7) {
    let row: Option<(Uuid7,)> = sqlx::query_as(queue::ASSIGN_HEAD)
        .bind(&other.scope.fleet_id)
        .bind(&other.held.runner)
        .bind(afd_runner::timing::RUN_TTL)
        .bind(afd_runner::timing::RUNNER_OFFLINE_AFTER)
        .bind(afd_state::sql::RUNNER_STATUS_ACTIVE)
        .bind(afd_state::sql::RUN_STATUS_ACTIVE)
        .bind(afd_state::sql::RUN_STATUS_EXPIRED)
        .bind(af_wire::durable_task::CAPABILITY)
        .bind(af_wire::durable_task::DurableTaskState::Ready.as_str())
        .bind(af_wire::durable_task::DurableTaskState::Running.as_str())
        .bind(afd_state::sql::FLEET_STATUS_ACTIVE)
        .bind(af_core::turn::status::RECEIVED)
        .bind(false)
        .bind(Producer::QuestionAnswer.as_str())
        .bind(Some(bogus))
        .bind(afd_billing::nanos::MS_PER_SEC)
        .bind(afd_billing::RUN_NANOS_PER_SEC)
        .bind(af_wire::usage::LineKind::Runtime.as_str())
        .bind(i64::from(u32::MAX))
        .bind(afd_db::test_util::mint_id())
        .bind(None::<&Uuid7>)
        .bind(af_core::lane::lane_type::CHAT)
        .bind(af_core::lane::lane_type::TASK)
        .bind(af_core::lane::status::RUNNING)
        .bind(Producer::SlackMention.as_str())
        .bind(afd_app::Provider::Slack.id())
        .bind(afd_app::slack::PERSON_ACTOR_PATTERN)
        .bind(afd_app::slack::PERSON_ACTOR_SEPARATOR)
        .bind(None::<i64>)
        .bind(af_core::lane::status::ASSIGNING)
        .fetch_optional(&mut *conn(other).await)
        .await
        .expect("query succeeds");
    assert!(row.is_none());
}
