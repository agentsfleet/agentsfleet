//! Real decision receipts, external GitHub observations and committed ledger assertions.
use super::super::super::fixture::Case;
use super::super::{
    fixture::{Decisions, request},
    reply::known_result,
    steps::choose,
};
use af_core::id::Uuid7;
use af_wire::{
    decision::{DecisionAnswer, DecisionOutcome},
    durable_task::{
        DecisionDurableTaskVersion, DecisionReceipt, DurableTaskDisposition, DurableTaskReport,
        DurableTaskState,
    },
};
use afd_fleet::durable_task::DurableTaskSnapshot;
use afd_fleet::test_util::github::Server;
use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub(super) enum Observation {
    Success,
    /// A finished check another app posted, such as a Vercel deployment.
    ExternalSuccess,
    Failure,
    Pending,
    Missing,
    ChangedHead,
    Closed,
}

pub(super) async fn decision(
    fixture: &Decisions<'_>,
    task: DecisionDurableTaskVersion,
    checkpoint: &str,
) -> DurableTaskReport {
    let mut report = decided(fixture, task, "WAIT", DurableTaskDisposition::Waiting).await;
    report.checkpoint_id = Some(checkpoint.to_owned());
    report
}

/// A paid goal decision answering DONE, claimed as a completion.
pub(super) async fn completion(
    fixture: &Decisions<'_>,
    task: DecisionDurableTaskVersion,
) -> DurableTaskReport {
    decided(fixture, task, "DONE", DurableTaskDisposition::Complete).await
}

/// A paid goal decision answering CONTINUE, claimed from `checkpoint`.
pub(super) async fn continuing(
    fixture: &Decisions<'_>,
    task: DecisionDurableTaskVersion,
    checkpoint: &str,
) -> DurableTaskReport {
    let mut report = decided(fixture, task, "CONTINUE", DurableTaskDisposition::Continue).await;
    report.checkpoint_id = Some(checkpoint.to_owned());
    report
}

async fn decided(
    fixture: &Decisions<'_>,
    task: DecisionDurableTaskVersion,
    action: &str,
    disposition: DurableTaskDisposition,
) -> DurableTaskReport {
    let (_, body) = fixture.reserve(&fixture.goal_reservation(&task)).await;
    let request = request(&body);
    let mut result = known_result(&request);
    let answers = match &mut result.result {
        DecisionOutcome::Answered { answers } => Some(answers),
        _ => None,
    }
    .expect("paid goal answers");
    choose(answers, "next_action", action);
    // A runner waits or continues only while a statement is unmet: held
    // statements end the task done, whatever the next action says.
    if disposition != DurableTaskDisposition::Complete {
        for answer in answers.values_mut() {
            if let DecisionAnswer::Noul { noul } = answer {
                *noul = 0.0;
            }
        }
    }
    fixture
        .record(&request.call_id, DecisionReceipt::Provider { result })
        .await;
    DurableTaskReport {
        durable_task: task,
        disposition,
        decision_call_id: Some(request.call_id),
        checkpoint_id: None,
        covered_input_sequence: 0,
        effect_watermark: 0,
    }
}

pub(super) fn observe(server: &Server, observation: Observation) {
    let head = if matches!(observation, Observation::ChangedHead) {
        "f"
    } else {
        "0"
    }
    .repeat(40);
    let state = if matches!(observation, Observation::Closed) {
        "closed"
    } else {
        "open"
    };
    let repository = json!({"id":101,"full_name":"example/linkwarden"});
    server.push(
        json!({"fixture_request":{"method":"GET","path":"/repos/example/linkwarden/pulls/101"},
        "response":{"number":101,"state":state,"merged":false,
        "head":{"sha":head,"ref":"repair","repo":repository},
        "base":{"sha":"0".repeat(40),"ref":"main","repo":repository}}}),
    );
    if matches!(observation, Observation::ChangedHead | Observation::Closed) {
        return;
    }
    let (status, conclusion) = match observation {
        Observation::Success | Observation::ExternalSuccess => ("completed", Some("success")),
        Observation::Failure => ("completed", Some("failure")),
        _ => ("in_progress", None),
    };
    let runs = if matches!(observation, Observation::Missing) {
        vec![]
    } else {
        let (name, app) = if matches!(observation, Observation::ExternalSuccess) {
            ("Vercel – app", "vercel")
        } else {
            ("test", "github-actions")
        };
        vec![json!({"id":100,"name":name,"app":{"slug":app},
            "head_sha":head,"status":status,"conclusion":conclusion})]
    };
    server.push(json!({"fixture_request":{"method":"GET", "path":format!("/repos/example/linkwarden/commits/{head}/check-runs?filter=latest&per_page=100&page=1")},
        "response":{"total_count":runs.len(),"check_runs":runs}}));
    if matches!(observation, Observation::Missing) {
        server.push(json!({"fixture_request":{"method":"GET", "path":format!("/repos/example/linkwarden/commits/{head}/status")},
            "response":{"sha":head,"state":"pending","statuses":[]}}));
    }
}

pub(super) fn assert_state(
    snapshot: &DurableTaskSnapshot,
    state: DurableTaskState,
    checkpoint: &str,
) {
    assert_eq!(snapshot.context.state, state);
    assert_eq!(snapshot.context.generation, 2);
    assert_eq!(snapshot.context.stop_generation, 1);
    assert_eq!(snapshot.context.checkpoint_id.as_deref(), Some(checkpoint));
    assert_eq!(snapshot.context.usage.model_nanos, 3);
    assert!(snapshot.context.usage.running_nanos > 0);
}

pub(super) async fn checkpoint_row(case: &Case, checkpoint: &Uuid7) -> Value {
    sqlx::query_scalar("SELECT to_jsonb(c) FROM runner.checkpoints c WHERE id=$1")
        .bind(checkpoint)
        .fetch_one(
            &mut *case
                .held
                .fixtures
                .database
                .acquire()
                .await
                .expect("checkpoint observer"),
        )
        .await
        .expect("committed checkpoint retained")
}

pub(super) async fn counts(case: &Case, task: &Uuid7) -> (i64, i64, i64, i64, i64) {
    sqlx::query_as("SELECT (SELECT count(*) FROM loops.active_turns WHERE durable_task_id=$1 AND producer='durable_task_continuation'), (SELECT COALESCE(max(durable_task_generation),0) FROM loops.active_turns WHERE durable_task_id=$1 AND producer='durable_task_continuation'), (SELECT count(*) FROM fleet.tasks WHERE id=$1 AND wait_head IS NOT NULL AND wait_cancelled_at IS NULL), (SELECT count(*) FROM billing.usage_events WHERE run_id=$2), ((SELECT count(*) FROM loops.active_turns WHERE fleet_id=$3) + (SELECT count(*) FROM loops.done_turns WHERE fleet_id=$3))")
        .bind(task).bind(&case.held.run_key).bind(&case.held.fleet)
        .fetch_one(&mut *case.held.fixtures.database.acquire().await.expect("ledger observer"))
        .await.expect("native continuation, waits, accounting and turns")
}

pub(super) fn assert_counts(counts: (i64, i64, i64, i64, i64), state: DurableTaskState) {
    // The thread's turns: the source turn, the `access_saved` receipt recorded
    // when workspace GitHub was connected while the fleet was active, the
    // first-generation continuation the binding staged (settled once the task
    // moved past it), and a ready task's next continuation.
    let expected = match state {
        DurableTaskState::Ready => Some((1, 2, 0, 2, 4)),
        DurableTaskState::Waiting => Some((0, 0, 1, 2, 3)),
        // Blocked writes one `durable_task_report` turn queued for chat (M265_001 §5).
        DurableTaskState::Blocked => Some((0, 0, 0, 2, 4)),
        _ => None,
    }
    .expect("scenario uses Ready, Waiting or Blocked");
    assert_eq!(
        counts, expected,
        "one native continuation only when work is ready, one charged goal and runtime line"
    );
}
