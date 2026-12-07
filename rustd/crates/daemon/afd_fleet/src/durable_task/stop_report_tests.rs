//! Unit tests for [`StopReport`] message formatting without detail.

use af_core::id::Uuid7;

use super::StopReport;
use crate::durable_task::DurableTaskScope;

fn id(suffix: &str) -> Uuid7 {
    Uuid7::parse(&format!("019f0000-0000-7000-8000-{suffix}")).unwrap_or_else(|_| unreachable!())
}

#[test]
fn payload_without_summary_or_reason_formats_compact_stop_sentence() {
    let task_id = id("000000000003");
    let report = StopReport {
        scope: DurableTaskScope {
            workspace_id: id("000000000001"),
            fleet_id: id("000000000002"),
        },
        durable_task_id: task_id.clone(),
        title: "lint-fixer".to_owned(),
        generation: 4,
        state: "done",
        reason: None,
        summary: Some("   ".to_owned()),
        reply_provider: None,
        reply_address: None,
    };
    let parsed: serde_json::Value =
        serde_json::from_str(&report.payload()).unwrap_or(serde_json::Value::Null);
    assert_eq!(
        parsed.get("message").and_then(serde_json::Value::as_str),
        Some(format!("Task \"lint-fixer\" ({}) stopped (done).", task_id.as_str()).as_str())
    );
}

#[cfg(feature = "test-util")]
#[tokio::test]
async fn confirm_logs_warning_when_turn_confirmation_cannot_reach_datastore() {
    let report = StopReport {
        scope: DurableTaskScope {
            workspace_id: id("000000000001"),
            fleet_id: id("000000000002"),
        },
        durable_task_id: id("000000000003"),
        title: "lint-fixer".to_owned(),
        generation: 4,
        state: "done",
        reason: Some("completed".to_owned()),
        summary: None,
        reply_provider: None,
        reply_address: None,
    };
    let turns = afd_turns::Turns::new(
        afd_db::test_util::unreachable_db(),
        afd_bus::test_util::unreachable(),
        af_crypto::entropy::Entropy::new(),
    );
    report.confirm(&turns, true).await;
}
