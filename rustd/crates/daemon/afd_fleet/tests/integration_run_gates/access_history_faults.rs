//! An approval can still carry the original prompt when the call cannot be recovered.

use af_core::{error_code, test_util::trace::Capture};
use af_wire::access_verb::waiting_for_access;
use afd_approval::Decision;
use afd_db::config::DbRole;
use serde_json::json;

use super::Fixtures;
use super::access::{
    Live, REQUEST, SENTRY, answer, assert_credential_continuation, holds_sentry, raised,
};
use super::access_consent::deliver_next;
use super::access_history::record_access_calls;

// Value: protects=a card missing its stored service keeps the asking prompt
// and decision without guessing the identity of a recorded call;
// fails_when=a different call is replayed or the prompt is lost;
// seam=approval resolution and assignment over the isolated database.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_access_replay_keeps_the_prompt_when_the_card_lacks_a_service() {
    let fixtures = Fixtures::create_isolated().await;
    let live = Live::with_request(&fixtures, &json!({"message": REQUEST}).to_string()).await;
    let gate = raised(&fixtures, &live).await;
    let waiting = waiting_for_access(SENTRY);
    record_access_calls(
        &fixtures,
        &live,
        live.ready.turn_id.as_str(),
        &[(json!({"name": SENTRY}), &waiting)],
    )
    .await;
    let updated =
        sqlx::query("UPDATE fleet.approvals SET evidence = evidence - 'service' WHERE id = $1")
            .bind(&gate)
            .execute(
                &mut *fixtures
                    .database
                    .acquire()
                    .await
                    .expect("the isolated database"),
            )
            .await
            .expect("remove the service from the legacy card");
    assert_eq!(updated.rows_affected(), 1);
    let _ = live.report_waiting(&fixtures).await;
    answer(&fixtures, &live.ready.fleet, &gate, Decision::Denied).await;
    let (_, resumed) = deliver_next(
        &fixtures,
        &live.ready,
        "the answer is next",
        "the answer is delivered",
    )
    .await;
    assert_credential_continuation(&live, &resumed, "denied");
    assert_eq!(holds_sentry(&resumed), (false, false));
    fixtures.cleanup().await;
}

// Value: protects=an unavailable call read still delivers the approved run
// with the original prompt, its secret and one structured fallback event;
// fails_when=the optional history read blocks assignment or loses that prompt;
// seam=approval resolution and assignment over the isolated database.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_access_replay_keeps_the_prompt_when_call_history_is_unavailable() {
    let fixtures = Fixtures::create_isolated().await;
    let live = Live::with_request(&fixtures, &json!({"message": REQUEST}).to_string()).await;
    let gate = raised(&fixtures, &live).await;
    let waiting = waiting_for_access(SENTRY);
    record_access_calls(
        &fixtures,
        &live,
        live.ready.turn_id.as_str(),
        &[(json!({"name": SENTRY}), &waiting)],
    )
    .await;
    let _ = live.report_waiting(&fixtures).await;
    answer(&fixtures, &live.ready.fleet, &gate, Decision::Approved).await;

    let owner = fixtures.open(DbRole::Migrator).await;
    let mut connection = owner.acquire().await.expect("the isolated database owner");
    // The columns that reconcile a run takeover remain readable.
    sqlx::raw_sql(
        "REVOKE SELECT ON loops.items FROM api_runtime;
         GRANT SELECT (turn_id, fencing_token, sequence, tool, status, arguments, output, run_id)
         ON loops.items TO api_runtime",
    )
    .execute(&mut *connection)
    .await
    .expect("make only the optional call history unreadable");
    let captured = Capture::install();
    let (_, resumed) = deliver_next(
        &fixtures,
        &live.ready,
        "the answer is next",
        "the answer is delivered",
    )
    .await;
    let fallback = captured.only("run_history_unavailable");
    let query_error = error_code::INTERNAL_DB_QUERY.as_str();
    assert_eq!(fallback.field("error_code"), Some(query_error));
    assert_eq!(fallback.field("fleet_id"), Some(live.ready.fleet.as_str()));
    drop(captured);
    assert_credential_continuation(&live, &resumed, "approved");
    assert_eq!(holds_sentry(&resumed), (true, false));
    sqlx::query("GRANT SELECT ON loops.items TO api_runtime")
        .execute(&mut *connection)
        .await
        .expect("restore the isolated database's read privilege");
    drop(connection);
    owner.close().await;
    fixtures.cleanup().await;
}
