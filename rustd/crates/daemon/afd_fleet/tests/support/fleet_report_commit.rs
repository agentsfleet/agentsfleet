//! What the report suites share: the report they send, and the emptiness two
//! of them assert.
//!
//! Split out because the dimension has two shapes and they belong in separate
//! files — one proves the four writes commit together, the other proves an
//! empty assignment commits none of them — while the fixture between them is the
//! same run reported the same way.

use af_core::id::Uuid7;
use afd_fleet::run::usage::Pricing;
use afd_fleet::run::{Reported, Terminal, TerminalReport, Verdict};
use jiff::Timestamp;

use crate::report_seed::{DEEP_POOL, Held, SLICE_MS};
use crate::rows::Row;

/// A response Postgres refuses, after the settle has already written.
///
/// A NUL byte in a `text` value is rejected with `22021` — and a runner's
/// response text is bytes nothing upstream validates, so this is a report the
/// platform can actually receive rather than a seam invented for a test. It
/// fails at `UPDATE_TURN_RESULT`, the second statement in the
/// transaction: the charge is already written when it lands, which is exactly
/// the boundary this dimension is about.
pub(crate) const RESPONSE_POSTGRES_REFUSES: &str = "the answer\u{0}with a null in it";

/// The answer an accepted report carries, and the one the row must end up
/// holding.
pub(crate) const RESPONSE_ACCEPTED: &str = "the fleet finished and said this";

/// The event the fleet's next run resumes after, as the wire spells it.
pub(crate) const RESUME_TURN_ID: &str = "0198c3d2-1e00-7000-8000-00000000e5e0";

/// No usage line: admission charges nothing, and no report has committed.
pub(crate) const LEDGER_ROWS_BEFORE_SETTLE: i64 = 0;

/// One usage line: the report's final slice, however often it is re-sent.
pub(crate) const LEDGER_ROWS_AFTER_SETTLE: i64 = 1;

/// One terminal report over the seeded run, carrying `response_text`.
///
/// The verdict is clean on every call: what varies is whether Postgres will
/// store the answer and whether the assignment can still win. Holding everything
/// else fixed is what makes the wallet assertions read as one run reported
/// more than once.
pub(crate) fn report<'a>(
    run_id: &'a Uuid7,
    runner_id: &'a Uuid7,
    run: &'a Reported,
    priced: (&'a Uuid7, &'a Pricing),
    response_text: &'a str,
    now: Timestamp,
) -> TerminalReport<'a> {
    let (run_key, pricing) = priced;
    TerminalReport {
        effort_fallback: None,
        folded_through_sequence: None,
        durable_task_settlement: None,
        run_id,
        runner_id,
        run,
        run_key,
        requests: &[],
        pricing,
        outcome: Terminal {
            verdict: Verdict::Succeeded,
            response_text,
            tokens: 0,
            wall_ms: SLICE_MS,
            tool_calls: None,
        },
        parked_until: None,
        share_overlay: None,
        now,
    }
}

/// Not one of the four writes reached the datastore.
///
/// `why` names the route that got here, because three different empty assignments
/// share this assertion set and a bare failure would not say which one broke.
pub(crate) async fn assert_nothing_landed(held: &Held, why: &str) {
    let settled = held.fixtures.turn_settled(&held.turn_id).await;
    assert!(!settled, "{why}: the turn remains runnable");

    assert_eq!(
        held.fixtures.balance(&held.tenant).await,
        Some(DEEP_POOL),
        "{why}: a tenant charged for a run whose answer was never stored is the failure \
         this dimension names"
    );
    assert_eq!(
        held.fixtures
            .text(Row::Event(&held.fleet, &held.turn_id), "status")
            .await,
        Some(af_core::turn::status::RECEIVED.to_owned()),
        "{why}: the event was never ended"
    );
    assert_eq!(
        held.fixtures.ledger_rows(&held.turn_id).await,
        LEDGER_ROWS_BEFORE_SETTLE,
        "{why}: no usage line was logged; it belongs to a report that did not commit"
    );
}

/// Inserts a queued child turn pointing at `held.turn_id` via `resumes_turn_id`.
pub(crate) async fn seed_child_turn(
    held: &Held,
    id: &Uuid7,
    kind: af_wire::turn::TurnKind,
    actor: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut conn = held.fixtures.database.acquire().await?;
    sqlx::query(afd_turns::view::sql::INSERT_TURN)
        .bind(&held.fleet)
        .bind(id)
        .bind(&held.acquired.workspace_id)
        .bind(actor)
        .bind(kind.as_str())
        .bind(sqlx::types::Json(serde_json::json!({})))
        .bind(Some(&held.turn_id))
        .bind(af_core::turn::status::RECEIVED)
        .fetch_one(&mut *conn)
        .await?;
    Ok(())
}
