//! Every durable task stop writes one chat-queued `durable_task_report` turn,
//! carrying the task's reply destination so a Slack thread hears the fleet once.

use af_core::id::Uuid7;
use af_wire::turn::TurnKind;
use afd_turns::{IncomingTurn, Key, Producer, Reply, Turns};
use sqlx::PgConnection;

use super::DurableTaskScope;
use crate::Result;

/// Actor prefix recorded on every durable task stop report turn.
pub(crate) const REPORT_ACTOR: &str = "durable_task_report:";

/// Structured payload kind for a task stop report turn.
pub(crate) const REPORT_KIND: &str = "durable_task_report";

/// Stop state label recorded when a task run pauses to ask the person a question.
pub(crate) const STATE_QUESTION: &str = "question";

/// One task stop ready to be staged as a chat-queued report turn.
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

impl StopReport {
    /// Producer dedup key `<task id>:<generation>` (`M265_001` §5).
    #[must_use]
    pub(crate) fn key(&self) -> String {
        format!("{}:{}", self.durable_task_id.as_str(), self.generation)
    }

    fn actor(&self) -> String {
        format!("{REPORT_ACTOR}{}", self.durable_task_id.as_str())
    }

    fn reply(&self) -> Reply<'_> {
        match (
            self.reply_provider
                .as_deref()
                .and_then(afd_connector::Provider::parse),
            self.reply_address.as_deref(),
        ) {
            (Some(provider), Some(address)) => Reply::To {
                connector: provider.id(),
                address,
            },
            _ => Reply::None,
        }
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

    /// Stages this report turn inside the caller's transaction. Returns `true`
    /// when a new turn was inserted (not deduplicated by `<task id>:<generation>`).
    pub(crate) async fn stage(&self, turns: &Turns, connection: &mut PgConnection) -> Result<bool> {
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
        };
        let admitted = turns.stage_unbounded(connection, incoming).await?;
        Ok(!admitted.replayed)
    }

    /// Confirms a staged report turn after commit and emits `dt_report_turn_written`.
    pub(crate) async fn confirm(&self, turns: &Turns, inserted: bool) {
        if !inserted {
            return;
        }
        let key = self.key();
        if let Err(error) = turns.confirm(Producer::DurableTaskReport, &key).await {
            tracing::warn!(
                event = "dt_report_wake_failed",
                durable_task_id = self.durable_task_id.as_str(),
                error_code = %error.code()
            );
        }
        self.log_written();
    }

    /// Admits and wakes this report turn in its own transaction (used after
    /// metering exhaustion commits outside the fleet lock).
    pub(crate) async fn admit(&self, turns: &Turns) {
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
        };
        match turns.admit(incoming).await {
            Ok(admitted) if !admitted.replayed => self.log_written(),
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(
                    event = "dt_report_admit_failed",
                    durable_task_id = self.durable_task_id.as_str(),
                    generation = self.generation,
                    state = self.state,
                    error_code = %error.code()
                );
            }
        }
    }

    fn log_written(&self) {
        tracing::info!(
            event = "dt_report_turn_written",
            durable_task_id = self.durable_task_id.as_str(),
            generation = self.generation,
            state = self.state
        );
    }
}
