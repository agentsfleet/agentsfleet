//! A `Waiting` report rings the fleet's wake once the run frees the thread.
//!
//! The connection admits the answer turn while Run 1 still holds the thread,
//! so the ring that admission sends finds no free thread. The report's own
//! ring is what lets Run 2 start without waiting for the next recheck.

use std::borrow::Cow;
use std::time::Duration;

use af_crypto::entropy::Entropy;
use af_wire::report::{Outcome, ReportCheckpoint, ReportRequest, ReportTelemetry};
use afd_approval::{Decision, Inbox, Resolution};
use afd_bus::wake::Wake;
use afd_fleet::run::{RunService, Runs};
use afd_turns::Turns;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::access::{Live, answer, deliver_next, raised, run_identity};
use super::*;
use crate::report_seed::SLICE_MS;

/// How long the test waits for a ring that a working wake delivers at once.
const WITHIN: Duration = Duration::from_secs(10);

// Value: protects=a short answer reaches the model beside the preceding question
// and request even when no checkpoint exists; fails_when=only access gates
// recover their asking turn; seam=question report, inbox answer and assignment.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_checkpoint_free_question_answer_carries_what_the_fleet_asked() {
    let request = "Review the sample order and ask for a notebook color.";
    let question = "Should the notebooks be blue or green?";
    let fixtures = Fixtures::create().await;
    let source = afd_db::test_util::mint_id();
    let live = Live::with_request(
        &fixtures,
        &json!({"message": request, "reply_to_fleet_id": source}).to_string(),
    )
    .await;
    fixtures
        .seed_fleet(
            &source,
            &live.workspace,
            &live.ready.tenant,
            &crate::requests::placement_tag(&live.ready.fleet),
        )
        .await;
    let (run, fence) = run_identity(&live.payload);
    let mut report = waiting(&run, &live.ready.turn_id, fence);
    report.response_text = Cow::Borrowed(question);
    let now = fixtures.metered_since(&live.ready.fleet).await;
    Box::pin(fixtures.plane().report_with(
        &live.ready.runner,
        &report,
        now,
        None,
        &mut af_observability::verb_span::VerbClock::untimed(),
    ))
    .await
    .expect("the question is reported");
    let action: String = sqlx::query_scalar(
        "SELECT action_id::text FROM fleet.approvals WHERE turn_id = $1 AND approval_type = $2",
    )
    .bind(&live.ready.turn_id)
    .bind(afd_api_wire::approval::GATE_TYPE_QUESTION)
    .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("the reported question");
    let turns = Turns::new(
        fixtures.database.clone(),
        fixtures.bus().clone(),
        Entropy::new(),
    );
    let resolution = Inbox::new(fixtures.database.clone(), fixtures.bus().clone(), turns)
        .resolve(
            &action,
            Decision::Answered,
            "fixture:person",
            "Blue",
            Some(live.ready.fleet.as_str()),
        )
        .await
        .expect("the answer is recorded");
    assert!(matches!(resolution, Resolution::Resolved(_)));
    let (_, delivered) = deliver_next(
        &fixtures,
        &live.ready,
        "the answer is selectable",
        "the answer is delivered",
    )
    .await;
    let data = serde_json::to_vec(&delivered).expect("assignment encodes");
    let resumed: af_wire::run::RunPayload<'_> =
        serde_json::from_slice(&data).expect("runner assignment");
    assert!(resumed.turn_resume.is_none());
    let [asking] = <&[_; 1]>::try_from(resumed.history.as_slice())
        .expect("the assignment carries exactly one asking turn");
    assert_eq!(asking.message, request);
    assert_eq!(asking.answer, question);
    let answer = resumed
        .event
        .question_answer()
        .expect("the person's answer");
    assert_eq!(answer.message, "Blue");
    assert_eq!(answer.asked_turn_id, live.ready.turn_id.as_str());
    assert!(!resumed.event.request_json.contains("reply_to_fleet_id"));
    let (resumed_run, token) = run_identity(&delivered);
    let resumed_turn = Uuid7::parse(&resumed.event.turn_id).expect("continuation");
    let mut finished = waiting(&resumed_run, &resumed_turn, token);
    finished.outcome = Outcome::Processed;
    finished.response_text = Cow::Borrowed("Blue notebooks ordered");
    Box::pin(fixtures.plane().report_with(
        &live.ready.runner,
        &finished,
        fixtures.metered_since(&live.ready.fleet).await,
        None,
        &mut af_observability::verb_span::VerbClock::untimed(),
    ))
    .await
    .expect("the completed answer is reported");
    assert_returned_answer(&fixtures, &source).await;
    fixtures.cleanup().await;
}

async fn assert_returned_answer(fixtures: &Fixtures, source: &Uuid7) {
    let replies: Vec<String> = sqlx::query_scalar(
        "SELECT request_json ->> 'message' FROM loops.active_turns WHERE fleet_id=$1",
    )
    .bind(source)
    .fetch_all(&mut *fixtures.database.acquire().await.expect("connection"))
    .await
    .expect("returned answers");
    assert_eq!(replies.len(), 1, "{replies:?}");
    assert!(
        replies
            .first()
            .is_some_and(|text| text.ends_with("\nBlue notebooks ordered"))
    );
}

// Value: protects=a Waiting report rings the fleet's wake after the run frees
// its thread, so the answer turn the connection admitted starts at once;
// fails_when=finalize stops publishing on Waiting and the answer turn waits
// for the next recheck; seam=RunService::report_with over the lane's NATS and
// the wake listener on live Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_waiting_report_rings_the_fleets_wake() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    let (run, fence) = run_identity(&live.payload);
    // Raising and approving a restore card while Run 1 still holds the thread
    // admits the continuation turn before Run 1 settles as Waiting.
    let gate = raised(&fixtures, &live).await;
    answer(&fixtures, &live.ready.fleet, &gate, Decision::Approved).await;

    // A namespace of its own, so only this test's report reaches this wake.
    let namespace = format!("waiting-{}", afd_db::test_util::mint_id());
    let bus = afd_bus::test_util::lane_in(&namespace)
        .await
        .expect("the lane's NATS: run through make test-integration-rustd");
    let (wake, stop) = (Wake::default(), CancellationToken::new());
    let listening = wake
        .listen(&bus, &stop)
        .await
        .expect("the wake subscription opens");
    let plane = RunService {
        runs: Runs::new(fixtures.database.clone(), bus, Entropy::new()),
        ..fixtures.plane()
    };
    let mut rings = wake.generations();

    let request = waiting(&run, &live.ready.turn_id, fence);
    let now = fixtures.metered_since(&live.ready.fleet).await;
    Box::pin(plane.report_with(
        &live.ready.runner,
        &request,
        now,
        None,
        &mut af_observability::verb_span::VerbClock::untimed(),
    ))
    .await
    .expect("the waiting report settles");
    let rang = tokio::time::timeout(WITHIN, rings.wait_for(|seen| seen.rings() > 0))
        .await
        .is_ok();

    assert_eq!(
        (rang, wake.fleets().contains(&live.ready.fleet)),
        (true, true)
    );
    stop.cancel();
    drop((listening, plane));
    fixtures.cleanup().await;
}

/// A silent `Waiting` report for `run` on `turn`: the run asked for access and
/// says nothing until the answer turn resumes it.
fn waiting<'a>(run: &'a Uuid7, turn: &'a Uuid7, fence: u64) -> ReportRequest<'a> {
    ReportRequest {
        effort_fallback: None,
        artifacts: Vec::new(),
        folded_through_sequence: None,
        durable_task: None,
        run_id: Cow::Borrowed(run.as_str()),
        turn_id: Cow::Borrowed(turn.as_str()),
        fencing_token: fence,
        outcome: Outcome::Waiting,
        failure_reason: None,
        failure_detail: Cow::Borrowed(""),
        response_text: Cow::Borrowed(""),
        tokens: 0,
        requests: af_wire::usage::RequestLines::default(),
        telemetry: ReportTelemetry {
            time_to_first_token_ms: 0,
            wall_ms: u64::try_from(SLICE_MS).expect("a slice is positive"),
            segments: None,
        },
        checkpoint: ReportCheckpoint {
            last_turn_id: Cow::Borrowed(turn.as_str()),
        },
        tool_calls: None,
        parked_until: None,
        memory: Vec::new(),
        share_overlay: None,
    }
}
