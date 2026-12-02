//! Originating turn lookup along `resumes_turn_id` chains.
//!
//! One read serves both connection-consent fleet-origin checks (so a resumed
//! continuation of a fleet-started turn still waits on a person) and
//! server-derived `RunPayload::task_source` (so `task_start` binds the root
//! human turn and exact validated UTF-8 byte length across any number of
//! chained access requests, including Slack mentions).

use af_core::id::Uuid7;
use af_wire::run::TaskSource;

use crate::durable_task::accept::source::human_task_source;
use crate::error::{Result, query};

/// The turn that opened a run's `resumes_turn_id` chain.
#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct OriginTurn {
    pub(super) id: Uuid7,
    pub(super) actor: String,
    pub(super) producer: String,
    pub(super) request_json: String,
    pub(super) slack_person_allowed: bool,
}

impl OriginTurn {
    /// Whether this originating turn was started by another fleet.
    pub(super) fn is_fleet(&self) -> bool {
        afd_turns::view::is_fleet_actor(&self.actor)
    }

    /// Server-derived default `task_source` for `task_start`, matching the
    /// exact human-turn eligibility and UTF-8 message byte length validated by
    /// `durable_task::accept::source`.
    pub(super) fn task_source(&self) -> Option<TaskSource> {
        human_task_source(
            &self.id,
            &self.actor,
            &self.producer,
            self.slack_person_allowed,
            &self.request_json,
        )
    }
}

/// Walks `resumes_turn_id` from `turn_id` to the originating turn of the chain.
pub(super) async fn load(
    pool: &afd_db::Db,
    turn_id: &Uuid7,
    fleet_id: &Uuid7,
    workspace_id: &Uuid7,
) -> Result<Option<OriginTurn>> {
    let mut connection = pool.acquire().await?;
    sqlx::query_as(include_str!("select_origin_turn.sql"))
        .bind(turn_id)
        .bind(fleet_id)
        .bind(workspace_id)
        .bind(afd_connector::Provider::Slack.id())
        .bind(afd_connector::slack::PERSON_ACTOR_PATTERN)
        .bind(afd_connector::slack::PERSON_ACTOR_SEPARATOR)
        .fetch_optional(&mut *connection)
        .await
        .map_err(query("read the run turn's originating turn"))
}
