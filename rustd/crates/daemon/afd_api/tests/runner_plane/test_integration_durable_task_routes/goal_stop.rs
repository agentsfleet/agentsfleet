//! A task whose goal check picks `BLOCKED` ends blocked with its cause: the
//! run binds and checks its goal over HTTP, and reports on the runner's native
//! report lane, as a runner does.

use af_core::test_util::trace::Capture;
use af_wire::{
    decision::{DecisionAnswer, DecisionOutcome, NEXT_ACTION},
    durable_task::{
        DecisionDurableTaskVersion, DecisionReceipt, DurableTaskDisposition, DurableTaskReport,
    },
    protocol::StreamKind,
    report::{Outcome, ReportCheckpoint, ReportRequest, ReportTelemetry},
};
use afd_fleet::test_util::decision::known_result;
use std::borrow::Cow;

use super::binding::bind;
use super::decisions::{collection, goal, reserve};
use super::*;
use crate::harness::native::Session;

/// The runner's reply for a check that picked `BLOCKED`: what the run said,
/// then the cause.
const REPLY: &str = "The deploy key is missing.\n\nThe goal check judged this task blocked.";

/// A recorded goal answer that leaves the statement unmet and picks `BLOCKED`.
fn blocked(request: &af_wire::decision::DecisionRequest) -> DecisionReceipt {
    let mut result = known_result(request);
    let DecisionOutcome::Answered { answers } = &mut result.result else {
        unreachable!("the fixture answers every question");
    };
    for answer in answers.values_mut() {
        if let DecisionAnswer::Noul { noul } = answer {
            *noul = 0.0;
        }
    }
    answers.insert(
        NEXT_ACTION.to_owned(),
        DecisionAnswer::Choice {
            choice: "BLOCKED".to_owned(),
            confidence: Some(0.95),
            probabilities: [
                ("BLOCKED", 0.95),
                ("CONTINUE", 0.02),
                ("WAIT", 0.02),
                ("DONE", 0.01),
            ]
            .into_iter()
            .map(|(option, probability)| (option.to_owned(), probability))
            .collect(),
        },
    );
    DecisionReceipt::Provider { result }
}

/// The run's report of `task` stopped by `call`.
fn report<'a>(fixture: &'a Fixture, task: &str, call: &str) -> ReportRequest<'a> {
    let source: Cow<'a, str> = Cow::Owned(fixture.run.source.to_string());
    ReportRequest {
        effort_fallback: None,
        artifacts: Vec::new(),
        folded_through_sequence: None,
        durable_task: Some(DurableTaskReport {
            durable_task: DecisionDurableTaskVersion {
                durable_task_id: task.to_owned(),
                generation: 1,
            },
            disposition: DurableTaskDisposition::Blocked,
            decision_call_id: Some(call.to_owned()),
            checkpoint_id: None,
            covered_input_sequence: 0,
            effect_watermark: 0,
        }),
        run_id: Cow::Owned(fixture.run.id.to_string()),
        turn_id: source.clone(),
        fencing_token: fixture.run.fence,
        outcome: Outcome::Processed,
        failure_reason: None,
        failure_detail: Cow::Borrowed(""),
        response_text: Cow::Borrowed(REPLY),
        tokens: 0,
        requests: af_wire::usage::RequestLines::default(),
        telemetry: ReportTelemetry {
            time_to_first_token_ms: 0,
            wall_ms: 1000,
            segments: None,
        },
        checkpoint: ReportCheckpoint {
            last_turn_id: source,
        },
        tool_calls: None,
        parked_until: None,
        memory: Vec::new(),
        share_overlay: None,
    }
}

/// The task's state and the answer its turn kept.
async fn settled(fixture: &Fixture, task: &str) -> (String, String) {
    let mut connection = fixture.database.acquire().await.expect("a connection");
    let task = af_core::id::Uuid7::parse(task).expect("the bound task's id is canonical");
    let state = sqlx::query_scalar("SELECT status FROM fleet.tasks WHERE id = $1")
        .bind(&task)
        .fetch_one(&mut *connection)
        .await
        .expect("the task");
    let answer = sqlx::query_scalar("SELECT answer_text FROM loops.done_turns WHERE id = $1")
        .bind(&fixture.run.source)
        .fetch_one(&mut *connection)
        .await
        .expect("the turn");
    (state, answer)
}

// Value: protects=a task whose goal check picks BLOCKED settles blocked with
// goal_blocked and the runner's reply, through every production seam a runner
// crosses; fails_when=the report lane drops the task report, a judged stop is
// read as a failed save, or the reply becomes the completion_unverified
// notice; seam=the production router's run verbs and native report lane over
// live Postgres and NATS; no_claim=the reply's wording, which the runner owns.
#[tokio::test]
async fn a_task_whose_goal_check_picks_blocked_ends_blocked_with_its_cause() {
    let fixture = Fixture::create().await;
    let bound = bind(&fixture).await;
    let request = reserve(&fixture, &goal(&fixture, &bound)).await;
    let receipt = json!({"fencing_token": fixture.run.fence, "receipt": blocked(&request)});
    let item = format!("{}/{}", collection(&fixture), request.call_id);
    call(&fixture, Method::PATCH, &item, &receipt, StatusCode::OK).await;

    let capture = Capture::install();
    let mut session = Session::open(&fixture.router, Some(&fixture.runner.token))
        .await
        .expect("the runner opens its native session");
    let frame = json!({"type": "report", "request_id": 2,
        "request": report(&fixture, &bound.task, &request.call_id)});
    session.write(StreamKind::Reports, &frame).await;
    let ack: Value = session
        .read(StreamKind::Reports)
        .await
        .expect("the report is acknowledged")
        .decode()
        .expect("an acknowledgement");
    assert_eq!(field(&ack, "/type"), &json!("report_ack"), "{ack}");
    assert_eq!(field(&ack, "/answer/status"), &json!("ok"), "{ack}");
    let refusals: Vec<_> = capture
        .events()
        .into_iter()
        .filter(|event| event.field("event") == Some("dt_report_evidence_refused"))
        .collect();
    assert!(
        refusals.is_empty(),
        "the stop's evidence is refused: {refusals:?}"
    );
    assert_eq!(
        capture.only("dt_transition").field("reason"),
        Some("goal_blocked")
    );
    let (state, answer) = settled(&fixture, &bound.task).await;
    assert_eq!(state, "blocked");
    assert_eq!(answer, REPLY, "the runner's reply, not a notice");
    drop(session);
    fixture.finish().await;
}
