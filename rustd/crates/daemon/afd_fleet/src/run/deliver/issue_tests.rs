//! Unit tests for `issue` assignment preparation and single-connection degradation paths.

use super::withhold_task_tools;
use crate::policy::catalog::{TASK_TOOLS, offered};

#[cfg(feature = "test-util")]
#[path = "issue_fallback_tests.rs"]
mod fallback;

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
        reasoning_effort: None,
        attempt_id: test_dead::id(9),
        acquired: test_dead::acquired(),
        installed: installed::Installed {
            workspace_id: test_dead::id(2),
            name: "Support triage".to_owned(),
            model_ref: "anthropic/claude-opus-5".to_owned(),
            reasoning_effort: None,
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
        reasoning_effort: None,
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
fn valid_compaction_doc(expected: &af_context::Identity) -> serde_json::Value {
    serde_json::json!({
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
    })
}

#[cfg(feature = "test-util")]
#[expect(
    clippy::expect_used,
    reason = "unit test fails loudly on unmet preconditions"
)]
fn assert_corrupt_compaction_degrades(
    scope: String,
    expected: &af_context::Identity,
    mut valid_doc: serde_json::Value,
) {
    use super::super::compaction::decode_chat_compaction;

    assert_eq!(
        decode_chat_compaction(
            scope.clone(),
            Some(expected),
            Some(serde_json::json!({"bad": 1}))
        ),
        (None, None)
    );
    valid_doc
        .as_object_mut()
        .expect("json object")
        .insert("source_digest".to_owned(), serde_json::json!("not-64-hex"));
    assert_eq!(
        decode_chat_compaction(scope, Some(expected), Some(valid_doc)),
        (None, None)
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

    let (empty, wm) = decode_chat_compaction(scope.clone(), Some(&expected), None);
    let empty = empty.expect("absent compaction still returns inline shell");
    assert_eq!(empty.resource_version, 0);
    assert!(empty.checkpoint.is_none());
    assert_eq!(wm, None);

    let valid_doc = valid_compaction_doc(&expected);
    let (resp, wm) =
        decode_chat_compaction(scope.clone(), Some(&expected), Some(valid_doc.clone()));
    assert_eq!(resp.expect("valid response").resource_version, 2);
    assert_eq!(wm, Some(42));

    let mut other = expected.clone();
    other.model = "0".repeat(64);
    let (resp, wm) = decode_chat_compaction(scope.clone(), Some(&other), Some(valid_doc.clone()));
    assert!(resp.is_some());
    assert_eq!(wm, None);

    assert_corrupt_compaction_degrades(scope, &expected, valid_doc);
}

#[cfg(feature = "test-util")]
#[test]
#[expect(
    clippy::expect_used,
    reason = "unit test fails loudly on unmet preconditions"
)]
fn fresh_task_source_derives_human_and_slack_sources_in_rust() {
    use super::super::best_effort_fallback::fresh_task_source;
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
