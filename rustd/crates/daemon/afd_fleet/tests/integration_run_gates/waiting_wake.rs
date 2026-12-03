//! A `Waiting` report rings the fleet's wake once the run frees the thread.
//!
//! The connection admits the answer turn while Run 1 still holds the thread,
//! so the ring that admission sends finds no free thread. The report's own
//! ring is what lets Run 2 start without waiting for the next recheck.

use std::borrow::Cow;
use std::time::Duration;

use af_crypto::entropy::Entropy;
use af_wire::report::{Outcome, ReportCheckpoint, ReportRequest, ReportTelemetry};
use afd_bus::wake::Wake;
use afd_fleet::run::{RunService, Runs};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::access_consent::{ask_connected, connected_priya, run_identity};
use super::*;
use crate::grants::GITHUB;
use crate::report_seed::SLICE_MS;

/// How long the test waits for a ring that a working wake delivers at once.
const WITHIN: Duration = Duration::from_secs(10);

// Value: protects=a Waiting report rings the fleet's wake after the run frees
// its thread, so the answer turn the connection admitted starts at once;
// fails_when=finalize stops publishing on Waiting and the answer turn waits
// for the next recheck; seam=RunService::report_with over the lane's NATS and
// the wake listener on live Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_waiting_report_rings_the_fleets_wake() {
    let fixtures = Fixtures::create().await;
    let live = connected_priya(&fixtures).await;
    let (run, fence) = run_identity(&live.payload);
    let approved = ask_connected(
        &fixtures,
        &live.ready.runner,
        run.clone(),
        fence,
        GITHUB,
        Some(json!({"repositories": ["agentsfleet/linkwarden"], "access": "write"})),
    )
    .await;
    assert!(approved.approved_by_connection);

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
            last_response: Cow::Borrowed(""),
        },
        tool_calls: None,
        parked_until: None,
        memory: Vec::new(),
    }
}
