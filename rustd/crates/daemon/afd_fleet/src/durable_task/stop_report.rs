//! Each task stop records one report for its source conversation. A question
//! already shown on the task turn needs only delivery to its original connector.

use af_core::id::Uuid7;
use af_wire::turn::TurnKind;
use afd_turns::{IncomingTurn, Key, Producer, Reply, Turns};
use sqlx::PgConnection;

use super::DurableTaskScope;
use crate::{Result, run::Runs};
use afd_outbound::delivery::Delivery;

/// Actor prefix recorded on every durable task stop report turn.
pub(crate) const REPORT_ACTOR: &str = "durable_task_report:";

/// Structured payload kind for a task stop report turn.
pub(crate) const REPORT_KIND: &str = "durable_task_report";

/// Stop state label recorded when a task run pauses to ask the person a question.
pub(crate) const STATE_QUESTION: &str = "question";

/// One task stop ready to be recorded for its source conversation.
#[derive(Debug, Clone)]
pub(crate) struct StopReport {
    pub scope: DurableTaskScope,
    pub durable_task_id: Uuid7,
    pub title: String,
    pub generation: u64,
    pub state: &'static str,
    pub reason: Option<String>,
    pub summary: Option<String>,
    pub reply_provider: Option<String>,
    pub reply_address: Option<String>,
}

/// The post-commit notification for a newly recorded stop.
pub(crate) enum StagedReport {
    Replayed,
    Queued,
    Question(Option<Uuid7>),
}

impl StopReport {
    /// Producer dedup key `<task id>:<generation>` (`M265_001` §5).
    #[must_use]
    pub(crate) fn key(&self) -> String {
        format!("{}:{}", self.durable_task_id.as_str(), self.generation)
    }

    fn actor(&self) -> String {
        format!("{REPORT_ACTOR}{}", self.durable_task_id.as_str())
    }

    fn destination(&self) -> Option<(afd_connector::Provider, &str)> {
        Some((
            afd_connector::Provider::parse(self.reply_provider.as_deref()?)?,
            self.reply_address.as_deref()?,
        ))
    }

    fn reply(&self) -> Reply<'_> {
        self.destination()
            .map_or(Reply::None, |(provider, address)| Reply::To {
                connector: provider.id(),
                address,
            })
    }

    fn payload(&self) -> String {
        let detail = self
            .summary
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .or(self.reason.as_deref());
        let message = detail.map_or_else(
            || {
                format!(
                    "Task \"{}\" ({}) stopped ({}).",
                    self.title,
                    self.durable_task_id.as_str(),
                    self.state
                )
            },
            |text| {
                format!(
                    "Task \"{}\" ({}) stopped ({}): {text}",
                    self.title,
                    self.durable_task_id.as_str(),
                    self.state
                )
            },
        );
        serde_json::json!({
            "message": message,
            "kind": REPORT_KIND,
            "durable_task_id": self.durable_task_id,
            "title": self.title,
            "generation": self.generation,
            "state": self.state,
            "reason": self.reason,
            "summary": self.summary,
        })
        .to_string()
    }

    pub(crate) async fn stage(&self, turns: &Turns, connection: &mut PgConnection) -> Result<bool> {
        Ok(self.insert(turns, connection, None).await?.is_some())
    }

    async fn insert(
        &self,
        turns: &Turns,
        connection: &mut PgConnection,
        answer: Option<&str>,
    ) -> Result<Option<Uuid7>> {
        let key = self.key();
        let actor = self.actor();
        let payload = self.payload();
        let incoming = IncomingTurn {
            producer: Producer::DurableTaskReport,
            key: Key::Repeated(&key),
            fleet: &self.scope.fleet_id,
            workspace: &self.scope.workspace_id,
            actor: &actor,
            event_type: TurnKind::Chat,
            request_json: &payload,
            reply: self.reply(),
            sender_id: None,
        };
        Ok(turns
            .stage_without_fleet_lock(connection, incoming, answer)
            .await?)
    }

    /// The task turn already owns the newly raised card. Record the notification
    /// as settled so neither a new run nor an active run can ask for its answer.
    pub(crate) async fn stage_after_run(
        &self,
        runs: &Runs,
        connection: &mut PgConnection,
        question_raised: bool,
    ) -> Result<StagedReport> {
        let turns = runs.turns();
        let question = self
            .summary
            .as_deref()
            .filter(|_| question_raised && self.state == STATE_QUESTION);
        let Some(id) = self.insert(&turns, connection, question).await? else {
            return Ok(StagedReport::Replayed);
        };
        let Some(answer) = question else {
            return Ok(StagedReport::Queued);
        };
        let destination = match self.destination() {
            Some((provider, address)) => Some((provider, address.to_owned())),
            None => fleet_output_destination(connection, &self.scope).await?,
        };
        let delivery = match destination {
            Some((provider, destination)) => {
                runs.owe_delivery(
                    connection,
                    Delivery {
                        fleet_id: &self.scope.fleet_id,
                        workspace_id: &self.scope.workspace_id,
                        provider,
                        destination: &destination,
                        turn_id: &id,
                        answer,
                    },
                    af_core::clock::now(),
                )
                .await?
            }
            None => None,
        };
        Ok(StagedReport::Question(delivery))
    }

    /// Confirms a staged report turn after commit and emits `dt_report_turn_written`.
    pub(crate) async fn confirm_after_run(&self, runs: &Runs, staged: StagedReport) {
        match staged {
            StagedReport::Replayed => {}
            StagedReport::Question(delivery) => {
                if let Some(id) = delivery {
                    runs.wake_delivery(&id).await;
                }
                self.log_written();
            }
            StagedReport::Queued => self.confirm(&runs.turns(), true).await,
        }
    }

    pub(crate) async fn confirm(&self, turns: &Turns, inserted: bool) {
        if !inserted {
            return;
        }
        let key = self.key();
        if let Err(error) = turns.confirm(Producer::DurableTaskReport, &key).await {
            let (event, durable_task_id, error_code) = (
                "dt_report_wake_failed",
                self.durable_task_id.as_str(),
                error.code(),
            );
            tracing::warn!(event, durable_task_id, %error_code);
        }
        self.log_written();
    }

    fn log_written(&self) {
        let (event, durable_task_id, generation, state) = (
            "dt_report_turn_written",
            self.durable_task_id.as_str(),
            self.generation,
            self.state,
        );
        tracing::info!(event, durable_task_id, generation, state);
    }
}

async fn fleet_output_destination(
    connection: &mut PgConnection,
    scope: &DurableTaskScope,
) -> Result<Option<(afd_connector::Provider, String)>> {
    let row: Option<(Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT output_provider, output_address FROM fleet.fleets WHERE id = $1 AND workspace_id = $2",
    )
    .bind(&scope.fleet_id)
    .bind(&scope.workspace_id)
    .fetch_optional(connection)
    .await
    .map_err(crate::error::query("read fleet output destination"))?;
    let Some((Some(provider), Some(address))) = row else {
        return Ok(None);
    };
    Ok(afd_connector::Provider::parse(&provider).map(|parsed| (parsed, address)))
}

#[cfg(test)]
#[path = "stop_report_tests.rs"]
mod tests;
