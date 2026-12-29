//! Degradation and fail-closed tests for folded best-effort context loading.
#![expect(
    clippy::expect_used,
    reason = "unit tests fail loudly on unmet preconditions"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use af_wire::policy::ExecutionPolicy;

use super::{dead_checked, dead_policy};
use crate::run::deliver::ContextConn;
use crate::run::pull::{CheckedFleetWork, RunService};
use crate::run::test_dead;

#[derive(Debug)]
struct StubThread {
    calls: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl crate::run::history::Thread for StubThread {
    async fn finished_before(
        &self,
        _workspace: &af_core::id::Uuid7,
        _fleet: &af_core::id::Uuid7,
        _at: &afd_turns::view::Cursor,
        _after_sequence: Option<i64>,
        _limit: i64,
    ) -> crate::Result<Vec<crate::run::history::FinishedTurn>> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        Ok(vec![crate::run::history::FinishedTurn {
            turn_id: test_dead::id(40),
            created_at: test_dead::AT,
            sequence: 1,
            actor: "steer:user_1".to_owned(),
            kind: "chat".to_owned(),
            status: af_core::turn::status::PROCESSED.to_owned(),
            failure_reason: None,
            request_json: r#"{"message":"stubbed"}"#.to_owned(),
            answer_text: Some("ok".to_owned()),
            durable_task_id: None,
            task_title: None,
        }])
    }

    async fn calls_of_turns(
        &self,
        _workspace: &af_core::id::Uuid7,
        _fleet: &af_core::id::Uuid7,
        _turns: &[af_core::id::Uuid7],
        _max_bytes: usize,
    ) -> crate::Result<Vec<crate::run::history::CallRow>> {
        Ok(Vec::new())
    }

    fn page_turns(&self) -> i64 {
        10
    }
}

fn dead_issued(judged: bool) -> crate::run::Issued {
    use af_wire::decision::{
        DecisionApi, DecisionAssignment, DecisionCapabilities, DecisionProfile, DecisionThreshold,
        GoalDecisionPolicy,
    };

    let threshold = DecisionThreshold {
        probability_bps: 9000,
        confidence_bps: 9000,
    };
    crate::run::Issued {
        run_id: test_dead::id(11),
        created_at: test_dead::AT,
        decision: judged.then(|| {
            Box::new(DecisionAssignment {
                revision_id: test_dead::id(12).to_string(),
                profile: DecisionProfile {
                    model_id: test_dead::id(13).to_string(),
                    revision: "reviewed".to_owned(),
                    api: DecisionApi::Typesafe,
                    endpoint: "https://decision.example.test/v1".to_owned(),
                    model: "decision-model".to_owned(),
                    capabilities: DecisionCapabilities {
                        noul: true,
                        choice: true,
                        score: false,
                    },
                    input_max_bytes: 4096,
                },
                goal: GoalDecisionPolicy {
                    questions_revision: "dt-goal-v1".to_owned(),
                    statement_min_bps: 9000,
                    continue_action: threshold,
                    wait: threshold,
                },
            })
        }),
        task: None,
        expires_at: test_dead::AT,
    }
}

fn fresh_dead_checked() -> CheckedFleetWork {
    let mut checked = dead_checked();
    checked.acquired.opened.head = crate::run::envelope::HeadKind::Plain;
    checked.acquired.actor = "steer:user_1".to_owned();
    checked.acquired.request_json = r#"{"message":"ship it"}"#.to_owned();
    checked.acquired.opened.origin.producer = Some(afd_turns::Producer::Steer.as_str().to_owned());
    checked
}

fn dead_same_pool_plane() -> RunService {
    let mut plane = test_dead::plane();
    let shared = plane.runs.pool().clone();
    plane.memories = afd_memory::Memories::new(shared.clone(), af_crypto::entropy::Entropy::new());
    plane.thread = Arc::new(crate::run::history::Conversations::new(shared));
    plane
}

async fn assert_fresh_degrades_on_dead_pool(
    plane: &RunService,
    checked: &CheckedFleetWork,
    policy: &ExecutionPolicy<'_>,
) {
    let mut conn = ContextConn::new(plane.runs.pool());
    let fresh = plane
        .load_best_effort_context(&mut conn, checked, &dead_issued(true), false, policy)
        .await
        .expect("unjudged run degrades cleanly when pool is unreachable");
    assert!(fresh.compaction.is_none());
    assert_eq!(fresh.history.len(), 0);
    assert!(fresh.memory.is_none());
    assert_eq!(fresh.share_overlays.len(), 0);
    assert_eq!(fresh.unfinished_tasks.len(), 0);
    let src = fresh
        .task_source
        .expect("fresh judged turn derives task_source without DB");
    assert_eq!(src.turn_id, checked.acquired.turn_id.as_str());
    assert_eq!(src.bytes, "ship it".len());
}

async fn assert_resumed_degrades_on_dead_pool(
    plane: &RunService,
    resumed_checked: &CheckedFleetWork,
    policy: &ExecutionPolicy<'_>,
) {
    let mut conn = ContextConn::new(plane.runs.pool());
    let resumed = plane
        .load_best_effort_context(
            &mut conn,
            resumed_checked,
            &dead_issued(true),
            false,
            policy,
        )
        .await
        .expect("non-judged resumed turn degrades cleanly");
    assert!(resumed.task_source.is_none());
}

async fn assert_gate_and_helpers_degrade_on_dead_pool(
    plane: &RunService,
    checked: &CheckedFleetWork,
    resumed_checked: &CheckedFleetWork,
    policy: &ExecutionPolicy<'_>,
) {
    let mut gate_checked = fresh_dead_checked();
    gate_checked.event_type = af_wire::turn::TurnKind::Continuation;
    let mut conn = ContextConn::new(plane.runs.pool());
    let gate = plane
        .load_best_effort_context(&mut conn, &gate_checked, &dead_issued(false), false, policy)
        .await
        .expect("gate continuation degrades cleanly");
    assert_eq!(gate.history.len(), 0);
    assert!(gate.task_source.is_none());
    assert_fallback_helpers_degrade(
        plane,
        &mut conn,
        checked,
        resumed_checked,
        &gate_checked,
        policy,
    )
    .await;
}

async fn assert_fallback_helpers_degrade(
    plane: &RunService,
    conn: &mut ContextConn<'_>,
    checked: &CheckedFleetWork,
    resumed_checked: &CheckedFleetWork,
    gate_checked: &CheckedFleetWork,
    policy: &ExecutionPolicy<'_>,
) {
    assert_eq!(
        plane
            .load_optional_chat_compaction(conn, gate_checked, &dead_issued(false), false, policy)
            .await,
        (None, None)
    );
    assert!(
        plane
            .task_source(conn, checked, &dead_issued(true))
            .await
            .is_some()
    );
    assert!(
        plane
            .task_source(conn, resumed_checked, &dead_issued(true))
            .await
            .is_none()
    );
}

async fn assert_stub_thread_serves_history(
    plane: &mut RunService,
    checked: &CheckedFleetWork,
    policy: &ExecutionPolicy<'_>,
) {
    let calls = Arc::new(AtomicUsize::new(0));
    plane.thread = Arc::new(StubThread {
        calls: Arc::clone(&calls),
    });
    let mut conn = ContextConn::new(plane.runs.pool());
    let stubbed = plane
        .load_best_effort_context(&mut conn, checked, &dead_issued(false), false, policy)
        .await
        .expect("stubbed thread degrades cleanly");
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(
        stubbed.history.first().map(|t| t.message.as_ref()),
        Some("stubbed")
    );
}

#[tokio::test]
async fn best_effort_context_degrades_cleanly_in_one_acquire_on_unreachable_pool() {
    let mut plane = dead_same_pool_plane();
    let policy = dead_policy();
    let checked = fresh_dead_checked();
    let mut resumed_checked = fresh_dead_checked();
    resumed_checked.acquired.opened.origin.resumes_turn_id = Some(test_dead::id(50));

    assert_fresh_degrades_on_dead_pool(&plane, &checked, &policy).await;
    assert_resumed_degrades_on_dead_pool(&plane, &resumed_checked, &policy).await;
    assert_gate_and_helpers_degrade_on_dead_pool(&plane, &checked, &resumed_checked, &policy).await;
    assert_stub_thread_serves_history(&mut plane, &checked, &policy).await;
}

#[tokio::test]
async fn judged_non_task_run_fails_closed_when_pool_is_unreachable() {
    let plane = test_dead::plane();
    let policy = dead_policy();
    let mut judged_checked = fresh_dead_checked();
    judged_checked.acquired.opened.judged = true;
    let mut conn = ContextConn::new(plane.runs.pool());
    let judged_err = plane
        .load_best_effort_context(
            &mut conn,
            &judged_checked,
            &dead_issued(true),
            false,
            &policy,
        )
        .await
        .err()
        .expect("judged non-task run fails closed on pool acquire error");
    assert_eq!(
        judged_err.code(),
        af_core::error_code::INTERNAL_DB_UNAVAILABLE
    );
}
