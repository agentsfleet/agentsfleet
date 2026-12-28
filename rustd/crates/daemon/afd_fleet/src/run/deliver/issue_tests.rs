//! Unit tests for `issue` assignment preparation and single-connection degradation paths.

use super::withhold_task_tools;
use crate::policy::catalog::{TASK_TOOLS, offered};

#[test]
fn a_run_without_a_decision_profile_is_offered_no_task_tools() {
    let count = |tools: &[std::borrow::Cow<'_, str>]| {
        tools
            .iter()
            .filter(|t| TASK_TOOLS.contains(&t.as_ref()))
            .count()
    };
    let (mut incapable, mut unprofiled, mut judged) =
        (offered(false), offered(true), offered(true));
    withhold_task_tools(&mut incapable, false);
    withhold_task_tools(&mut unprofiled, false);
    withhold_task_tools(&mut judged, true);
    assert_eq!(count(&incapable), 0);
    assert_eq!(count(&unprofiled), 0);
    assert_eq!(count(&judged), TASK_TOOLS.len());
    assert_eq!(unprofiled.len(), incapable.len(), "only the task tools go");
}

#[cfg(feature = "test-util")]
fn dead_checked() -> crate::run::pull::CheckedFleetWork {
    use crate::run::{installed, pull::CheckedFleetWork, start_check, test_dead};
    CheckedFleetWork {
        attempt_id: test_dead::id(9),
        acquired: test_dead::acquired(),
        installed: installed::Installed {
            workspace_id: test_dead::id(2),
            name: "Support triage".to_owned(),
            model_ref: "anthropic/claude-opus-5".to_owned(),
            http_egress: af_fleet_runtime::config::HttpEgress::Restricted,
            package_domains: false,
        },
        event_type: af_wire::turn::TurnKind::Chat,
        resolved: afd_credential::provider::Resolved::new(
            afd_billing::Posture::Platform,
            "anthropic".into(),
            "claude-opus-5".into(),
            200_000,
            None,
            af_crypto::secret::SecretString::new("sk-ant-not-a-real-key".to_owned()),
        ),
        billed: start_check::Billed {
            tenant_id: test_dead::id(3),
            posture: afd_billing::Posture::Platform,
            provider: "anthropic".into(),
            model: "claude-opus-5".into(),
        },
    }
}

#[cfg(feature = "test-util")]
fn dead_policy() -> af_wire::policy::ExecutionPolicy<'static> {
    use std::borrow::Cow;
    af_wire::policy::ExecutionPolicy {
        inference: None,
        model_context_tokens: 0,
        network_policy: af_wire::policy::NetworkPolicy::default(),
        tools: Vec::new(),
        secrets_map: None,
        mintable: Vec::new(),
        mcp_servers: Vec::new(),
        provider: Cow::Borrowed("anthropic"),
        api_key: Cow::Borrowed("fixture-key"),
        inference_host: Cow::Borrowed("api.example"),
        base_url: None,
        repository_binding: None,
        context: af_wire::policy::ContextBudget {
            memory_checkpoint_every: 5,
            stage_chunk_threshold: 0.75,
            model: Cow::Borrowed("model"),
            context_cap_tokens: 0,
        },
    }
}

#[cfg(feature = "test-util")]
#[tokio::test]
async fn best_effort_context_loaders_degrade_cleanly_when_shared_pool_is_unreachable() {
    use super::super::ContextConn;
    use crate::run::test_dead;

    let plane = test_dead::plane();
    let checked = dead_checked();
    let policy = dead_policy();
    let mut conn = ContextConn::new(plane.runs.pool());
    assert!(
        plane
            .window_for(&mut conn, &checked.acquired)
            .await
            .is_none()
    );
    assert_eq!(
        plane
            .load_share_overlays(&mut conn, &checked.acquired.lane_id)
            .await,
        Vec::new()
    );
    assert_eq!(
        plane
            .load_chat_compaction(&mut conn, &checked, &policy)
            .await,
        (None, None)
    );
    assert_eq!(
        plane
            .assignment_history_on(&mut conn, &checked, false, None)
            .await,
        Vec::new()
    );
    assert_eq!(
        conn.take_or_acquire()
            .await
            .map(|_conn| ())
            .map_err(|err| err.code()),
        Err(af_core::error_code::INTERNAL_DB_UNAVAILABLE)
    );
    conn.release();
}

#[cfg(feature = "test-util")]
#[tokio::test]
async fn shared_pool_context_loaders_degrade_cleanly_when_pool_is_unreachable() {
    use super::super::ContextConn;
    use crate::run::test_dead;

    let mut plane = test_dead::plane();
    let shared = plane.runs.pool().clone();
    plane.memories = afd_memory::Memories::new(shared.clone(), af_crypto::entropy::Entropy::new());
    plane.thread = std::sync::Arc::new(crate::run::history::Conversations::new(shared));
    let checked = dead_checked();
    let mut conn = ContextConn::new(plane.runs.pool());
    assert!(
        plane
            .window_for(&mut conn, &checked.acquired)
            .await
            .is_none()
    );
    assert_eq!(
        plane
            .assignment_history_on(&mut conn, &checked, false, None)
            .await,
        Vec::new()
    );
}

#[cfg(feature = "test-util")]
#[derive(Debug)]
struct StubThread {
    calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

#[cfg(feature = "test-util")]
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
        self.calls
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(vec![crate::run::history::FinishedTurn {
            turn_id: crate::run::test_dead::id(40),
            created_at: crate::run::test_dead::AT,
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

#[cfg(feature = "test-util")]
fn dead_issued(judged: bool) -> crate::run::Issued {
    use crate::run::test_dead;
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

#[cfg(feature = "test-util")]
fn fresh_dead_checked() -> crate::run::pull::CheckedFleetWork {
    let mut checked = dead_checked();
    checked.acquired.opened.head = crate::run::envelope::HeadKind::Plain;
    checked.acquired.actor = "steer:user_1".to_owned();
    checked.acquired.request_json = r#"{"message":"ship it"}"#.to_owned();
    checked.acquired.opened.origin.producer = Some(afd_turns::Producer::Steer.as_str().to_owned());
    checked
}

#[cfg(feature = "test-util")]
#[tokio::test]
#[expect(
    clippy::expect_used,
    reason = "unit test fails loudly on unmet preconditions"
)]
async fn best_effort_context_degrades_cleanly_in_one_acquire_on_unreachable_pool() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::super::ContextConn;
    use crate::run::test_dead;

    // 1. Same-pool memories + thread on a dead pool: degrades in one failed acquire
    //    and still derives fresh `task_source` directly in Rust (0 SQL).
    let mut plane = test_dead::plane();
    let shared = plane.runs.pool().clone();
    plane.memories = afd_memory::Memories::new(shared.clone(), af_crypto::entropy::Entropy::new());
    plane.thread = Arc::new(crate::run::history::Conversations::new(shared));
    let policy = dead_policy();

    let checked = fresh_dead_checked();
    let mut conn = ContextConn::new(plane.runs.pool());
    let fresh = plane
        .load_best_effort_context(&mut conn, &checked, &dead_issued(true), false, &policy)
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

    // 2. Resumed judged turn on dead pool logs `EVENT_TASK_SOURCE_UNREAD` -> `None`.
    let mut resumed_checked = fresh_dead_checked();
    resumed_checked.acquired.opened.origin.resumes_turn_id = Some(test_dead::id(50));
    let mut conn = ContextConn::new(plane.runs.pool());
    let resumed = plane
        .load_best_effort_context(
            &mut conn,
            &resumed_checked,
            &dead_issued(true),
            false,
            &policy,
        )
        .await
        .expect("non-judged resumed turn degrades cleanly");
    assert!(resumed.task_source.is_none());

    // 3. Unjudged gate continuation on dead pool degrades cleanly.
    let mut gate_checked = fresh_dead_checked();
    gate_checked.event_type = af_wire::turn::TurnKind::Continuation;
    let mut conn = ContextConn::new(plane.runs.pool());
    let gate = plane
        .load_best_effort_context(
            &mut conn,
            &gate_checked,
            &dead_issued(false),
            false,
            &policy,
        )
        .await
        .expect("gate continuation degrades cleanly");
    assert_eq!(gate.history.len(), 0);
    assert!(gate.task_source.is_none());

    assert_eq!(
        plane
            .load_optional_chat_compaction(
                &mut conn,
                &gate_checked,
                &dead_issued(false),
                false,
                &policy
            )
            .await,
        (None, None)
    );
    assert!(
        plane
            .task_source(&mut conn, &checked, &dead_issued(true))
            .await
            .is_some()
    );
    assert!(
        plane
            .task_source(&mut conn, &resumed_checked, &dead_issued(true))
            .await
            .is_none()
    );

    // 4. Custom `Thread` fake (`page_turns_for_pool == None`) still serves history
    //    even when the run pool is unreachable.
    let calls = Arc::new(AtomicUsize::new(0));
    plane.thread = Arc::new(StubThread {
        calls: Arc::clone(&calls),
    });
    let mut conn = ContextConn::new(plane.runs.pool());
    let stubbed = plane
        .load_best_effort_context(&mut conn, &checked, &dead_issued(false), false, &policy)
        .await
        .expect("stubbed thread degrades cleanly");
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(
        stubbed.history.first().map(|t| t.message.as_ref()),
        Some("stubbed")
    );
}

#[cfg(feature = "test-util")]
#[tokio::test]
#[expect(
    clippy::expect_used,
    reason = "unit test fails loudly on unmet preconditions"
)]
async fn judged_non_task_run_fails_closed_when_pool_is_unreachable() {
    use super::super::ContextConn;
    use crate::run::test_dead;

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

#[cfg(feature = "test-util")]
#[test]
#[expect(
    clippy::expect_used,
    reason = "unit test fails loudly on unmet preconditions"
)]
fn decode_chat_compaction_handles_absent_valid_mismatched_and_corrupt_documents() {
    use super::super::compaction::{chat_compaction_identity, decode_chat_compaction};
    use crate::run::test_dead;

    let scope = afd_turns::context::fleet_identity(&test_dead::id(1));
    let policy = dead_policy();
    let expected = chat_compaction_identity(&scope, "Support triage", &policy)
        .expect("compaction identity computes");

    // Absent row yields empty inline response and no watermark.
    let (empty, wm) = decode_chat_compaction(scope.clone(), Some(&expected), None);
    let empty = empty.expect("absent compaction still returns inline shell");
    assert_eq!(empty.resource_version, 0);
    assert!(empty.checkpoint.is_none());
    assert_eq!(wm, None);

    // Valid matching checkpoint yields response + covered_through watermark.
    let valid_doc = serde_json::json!({
        "format_version": 1,
        "identity": {
            "scope": expected.scope,
            "model": expected.model,
            "pinned": expected.pinned,
        },
        "generation": 2,
        "covered_through": 42,
        "source_digest": "a".repeat(64),
        "summary": {
            "goal": "triage",
            "constraints": [],
            "decisions": [],
            "completed": [],
            "remaining": [],
            "references": [],
        },
    });
    let (resp, wm) =
        decode_chat_compaction(scope.clone(), Some(&expected), Some(valid_doc.clone()));
    assert_eq!(resp.expect("valid response").resource_version, 2);
    assert_eq!(wm, Some(42));

    // Mismatched identity returns response without watermark.
    let mut other = expected.clone();
    other.model = "0".repeat(64);
    let (resp, wm) = decode_chat_compaction(scope.clone(), Some(&other), Some(valid_doc.clone()));
    assert!(resp.is_some());
    assert_eq!(wm, None);

    // Unparseable JSON degrades to (None, None).
    assert_eq!(
        decode_chat_compaction(
            scope.clone(),
            Some(&expected),
            Some(serde_json::json!({"bad": 1}))
        ),
        (None, None)
    );

    // Structurally parseable JSON failing `validate_document()` degrades to (None, None).
    let mut invalid = valid_doc;
    invalid
        .as_object_mut()
        .expect("json object")
        .insert("source_digest".to_owned(), serde_json::json!("not-64-hex"));
    assert_eq!(
        decode_chat_compaction(scope, Some(&expected), Some(invalid)),
        (None, None)
    );
}

#[cfg(feature = "test-util")]
#[test]
#[expect(
    clippy::expect_used,
    reason = "unit test fails loudly on unmet preconditions"
)]
fn fresh_task_source_derives_human_and_slack_sources_in_rust() {
    use super::fresh_task_source;
    use crate::run::test_dead;

    let mut acq = test_dead::acquired();
    assert!(
        fresh_task_source(&acq).is_none(),
        "missing producer -> None"
    );

    acq.actor = "steer:user_1".to_owned();
    acq.request_json = r#"{"message":"deploy"}"#.to_owned();
    acq.opened.origin.producer = Some(afd_turns::Producer::Steer.as_str().to_owned());
    let steer = fresh_task_source(&acq).expect("steer task source");
    assert_eq!(steer.turn_id, acq.turn_id.as_str());
    assert_eq!(steer.bytes, "deploy".len());

    acq.actor = "slack:T0001:U0001".to_owned();
    acq.request_json = r#"{"message":"[Slack] hi","human_message":"hi"}"#.to_owned();
    acq.opened.origin.producer = Some(afd_turns::Producer::SlackMention.as_str().to_owned());
    acq.opened.origin.slack_person_allowed = false;
    assert!(fresh_task_source(&acq).is_none());

    acq.opened.origin.slack_person_allowed = true;
    let slack = fresh_task_source(&acq).expect("allowed Slack mention");
    assert_eq!(slack.bytes, "hi".len());
}

#[cfg(feature = "test-util")]
#[tokio::test]
#[expect(
    clippy::expect_used,
    reason = "integration unit test fails loudly on unmet preconditions"
)]
async fn test_integration_context_conn_reuses_and_hands_off_connection() {
    use afd_db::config::DbRole;
    use afd_db::test_util::TestDatabase;

    use super::super::ContextConn;

    let lane = TestDatabase::shared();
    let db = lane.open(DbRole::Api, &[]).await;
    let before = db.acquires();
    let mut conn = ContextConn::new(&db);
    let _ = conn.get().await.expect("lazy acquire");
    let taken = conn.take_or_acquire().await.expect("hand off existing");
    conn.put(taken);
    conn.release();
    assert_eq!(db.acquires() - before, 1);
    db.close().await;
    lane.cleanup().await;
}
