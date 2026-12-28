//! A dashboard address returns one successful answer as a fresh fleet steer.
//! This turn carries no reply destination. The fleets can continue explicitly.

use af_core::id::Uuid7;
use af_validate::TEXT_MAX_CHARS;
use af_wire::turn::{FleetSteerBody, TurnKind};
use afd_state::FleetStatus;
use afd_turns::view::{FleetSteered, Steer};
use afd_turns::{IncomingTurn, Key, Producer, Reply};
use sqlx::PgConnection;
use std::borrow::Cow;

use super::{CONTEXT_COMMIT, Result, Runs, TerminalReport, query};

#[derive(sqlx::FromRow)]
pub(super) struct Destination {
    fleet: Uuid7,
    sender_name: String,
    root_id: Uuid7,
}

impl TerminalReport<'_> {
    pub(super) fn returns_answer(&self) -> bool {
        self.run.addressed
            && self.outcome.verdict.succeeded()
            && !self.outcome.response_text.trim().is_empty()
    }

    /// The source might have disappeared or been archived during inference.
    pub(super) async fn lock_destination(
        &self,
        connection: &mut PgConnection,
    ) -> Result<Option<Destination>> {
        if !self.returns_answer() {
            return Ok(None);
        }
        sqlx::query_as::<_, Destination>(include_str!("../sql/lock_addressed_reply.sql"))
            .bind(&self.run.workspace_id)
            .bind(&self.run.fleet_id)
            .bind(&self.run.turn_id)
            .bind(FleetStatus::Active.as_str())
            .fetch_optional(connection)
            .await
            .map_err(query(CONTEXT_COMMIT))
    }
}

pub(super) struct Queued {
    fleet: Uuid7,
    receipt: FleetSteered,
    message: String,
}

impl Queued {
    pub(super) async fn publish(self, runs: &Runs, sender: &Uuid7) {
        if let Some(frame) = self.receipt.admission(sender, &self.message) {
            Steer::new(runs.turns())
                .announce(self.fleet.as_str(), &frame)
                .await;
        }
        afd_bus::wake::publish(&runs.streams(), self.fleet).await;
    }
}

impl Destination {
    /// Stage the scrubbed answer atomically with the successful report. A
    /// duplicate receipt cannot enqueue another turn or spend another token.
    pub(super) async fn stage(
        self,
        runs: &Runs,
        connection: &mut PgConnection,
        report: &TerminalReport<'_>,
    ) -> Result<Option<Queued>> {
        let run = report.run;
        let body = FleetSteerBody::new(
            &reply_text(report.outcome.response_text),
            run.fleet_id.as_str(),
            &self.sender_name,
            run.turn_id.as_str(),
        );
        let payload = serde_json::to_string(&body).map_err(af_core::json::Unreadable::from)?;
        let key = format!("addressed-reply:{}", self.root_id.as_str());
        let actor = afd_turns::view::fleet_actor(&run.fleet_id);
        let incoming = IncomingTurn {
            producer: Producer::Steer,
            key: Key::Repeated(&key),
            fleet: &self.fleet,
            workspace: &run.workspace_id,
            actor: &actor,
            event_type: TurnKind::Chat,
            request_json: &payload,
            reply: Reply::None,
            sender_id: Some(&run.fleet_id),
        };
        let inserted = runs
            .turns()
            .stage_without_fleet_lock(connection, incoming, None)
            .await?;
        Ok(inserted.map(|id| Queued {
            fleet: self.fleet,
            receipt: FleetSteered {
                turn_id: id.to_string(),
                admitted_at: Some(report.now),
            },
            message: body.message.into_owned(),
        }))
    }
}

/// Keep the full report on the recipient. Its copy is subject to the same
/// text limit as an explicit fleet steer, before adding the sender line.
fn reply_text(answer: &str) -> Cow<'_, str> {
    const NOTICE: &str = "\n[Excerpt. Open the sending fleet for the full answer.]";
    if answer.len() <= TEXT_MAX_CHARS || answer.chars().count() <= TEXT_MAX_CHARS {
        return Cow::Borrowed(answer);
    }
    let mut excerpt: String = answer
        .chars()
        .take(TEXT_MAX_CHARS.saturating_sub(NOTICE.len()))
        .collect();
    excerpt.push_str(NOTICE);
    Cow::Owned(excerpt)
}

#[cfg(test)]
mod tests {
    use super::{Cow, TEXT_MAX_CHARS, reply_text};

    #[test]
    fn returns_full_unicode_answers_up_to_the_steer_limit() {
        let mut text = "🦉".repeat(TEXT_MAX_CHARS);
        assert!(matches!(reply_text(&text), Cow::Borrowed(_)));
        text.push('!');
        let excerpt = reply_text(&text);
        assert_eq!(excerpt.chars().count(), TEXT_MAX_CHARS);
        assert!(excerpt.ends_with("full answer.]"));
    }
}
