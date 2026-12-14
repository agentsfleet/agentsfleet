//! Row readers for [`Lane`]: what a fixture asserts against after it acts.
//!
//! Split from `gate_lane.rs` (RULE FLL). That file builds the lane and seeds
//! rows; this one reads them back. A second `impl Lane` block, so callers reach
//! these exactly as before — `lane.status_of(...)`, `lane.event_count()`.

use super::Lane;
use af_core::id::Uuid7;

impl Lane {
    /// The status column of one gate, by action.
    pub(crate) async fn status_of(&self, action: &Uuid7) -> String {
        sqlx::query_scalar("SELECT status FROM fleet.approvals WHERE action_id = $1")
            .bind(action)
            .fetch_one(&mut *self.connection().await)
            .await
            .expect("the gate row is readable")
    }

    /// One column of one gate's row, as text.
    pub(crate) async fn gate_column(&self, action: &Uuid7, column: &str) -> String {
        // The column name is a literal from this suite, never input.
        let statement = sqlx::AssertSqlSafe(format!(
            "SELECT {column}::text FROM fleet.approvals WHERE action_id = $1"
        ));
        sqlx::query_scalar(statement)
            .bind(action)
            .fetch_one(&mut *self.connection().await)
            .await
            .expect("the gate column must be readable as text")
    }

    /// How many events this lane's fleet holds.
    pub(crate) async fn event_count(&self) -> i64 {
        sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM loops.active_turns WHERE fleet_id = $1 AND opened_at IS NOT NULL) \
                  + (SELECT count(*) FROM loops.done_turns WHERE fleet_id = $1 AND opened_at IS NOT NULL)",
        )
        .bind(&self.fleet)
        .fetch_one(&mut *self.connection().await)
        .await
        .expect("the count must run")
    }

    /// One column of one event row, as text.
    ///
    /// `event` is text because the continuation ids a resolve reports are; it
    /// is parsed here so the read binds the `uuid` the column holds.
    pub(crate) async fn event_column(&self, event: &str, column: &str) -> Option<String> {
        let event = Uuid7::parse(event).expect("an event id is a UUIDv7");
        // The callers name the event's wire columns; the turn spells three of them anew.
        let column = match column {
            "event_type" => "kind",
            "resumes_turn_id" => "resumes_turn_id",
            "response_text" => "answer_text",
            other => other,
        };
        let statement = if matches!(
            column,
            "answer_text"
                | "wall_ms"
                | "token_count"
                | "failure_reason"
                | "failure_detail"
                | "settled_at"
        ) {
            sqlx::AssertSqlSafe(format!(
                "SELECT {column}::text FROM loops.done_turns \
                 WHERE fleet_id = $1 AND id = $2 AND opened_at IS NOT NULL"
            ))
        } else {
            sqlx::AssertSqlSafe(format!(
                "SELECT {column}::text FROM loops.active_turns \
                 WHERE fleet_id = $1 AND id = $2 AND opened_at IS NOT NULL \
                 UNION ALL \
                 SELECT {column}::text FROM loops.done_turns \
                 WHERE fleet_id = $1 AND id = $2 AND opened_at IS NOT NULL"
            ))
        };
        sqlx::query_scalar::<_, Option<String>>(statement)
            .bind(&self.fleet)
            .bind(&event)
            .fetch_optional(&mut *self.connection().await)
            .await
            .expect("the event read must run")
            .flatten()
    }

    /// How many turns `producer` keyed on `action`.
    pub(crate) async fn continuations(&self, producer: afd_turns::Producer, action: &Uuid7) -> i64 {
        sqlx::query_scalar::<_, i64>(
            "SELECT (SELECT count(*) FROM loops.active_turns WHERE producer = $1 AND producer_key = $2) \
                  + (SELECT count(*) FROM loops.done_turns WHERE producer = $1 AND producer_key = $2)",
        )
        .bind(producer.as_str())
        .bind(action.as_str())
        .fetch_one(&mut *self.connection().await)
        .await
        .expect("the ledger reads")
    }

    /// The answer turn keyed on `action` remains available for a ledger
    /// assignment.
    pub(crate) async fn continuation_is_unsettled(&self, action: &Uuid7) -> bool {
        let mut connection = self.connection().await;
        sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM loops.active_turns \
             WHERE producer = $1 AND producer_key = $2)",
        )
        .bind(afd_turns::Producer::QuestionAnswer.as_str())
        // The turn key is TEXT: the gate's action id, spelled out.
        .bind(action.as_str())
        .fetch_optional(&mut *connection)
        .await
        .expect("the ledger reads")
        .unwrap_or(false)
    }
}
