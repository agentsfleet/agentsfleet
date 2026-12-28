//! Unit tests for `AssignmentContextRow` decoding across all 7 `UNION ALL` branches.

use af_core::error_code;
use af_core::id::{ENTROPY_LEN, Uuid7};
use af_wire::durable_task::{DurableTaskCandidatePullRequest, DurableTaskCheck, DurableTaskState};
use af_wire::memory::Visibility;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use serde_json::json;

use super::{
    AssignmentContextRow, ROW_KIND_COMPACTION, ROW_KIND_HISTORY_CALL, ROW_KIND_HISTORY_TURN,
    ROW_KIND_MEMORY, ROW_KIND_ORIGIN_TURN, ROW_KIND_SHARE_OVERLAY, ROW_KIND_UNFINISHED_TASK,
    decode_rows,
};

#[expect(
    clippy::expect_used,
    reason = "fixed test timestamp encodes deterministically"
)]
fn id(seed: u8) -> Uuid7 {
    Uuid7::encode(Timestamp::constant(1_767_225_600, 0), [seed; ENTROPY_LEN]).expect("uuid7")
}

fn empty_row(row_kind: &str) -> AssignmentContextRow {
    AssignmentContextRow {
        row_kind: row_kind.to_owned(),
        compaction_document: None,
        compaction_watermark: None,
        turn_id: None,
        created_at: None,
        updated_at: None,
        sequence: None,
        fencing_token: None,
        actor: None,
        kind: None,
        status: None,
        failure_reason: None,
        request_json: None,
        answer_text: None,
        durable_task_id: None,
        task_title: None,
        tool: None,
        arguments: None,
        output: None,
        memory_fleet_id: None,
        writer_fleet_name: None,
        memory_key: None,
        memory_content: None,
        memory_category: None,
        workspace_visible: None,
        share_overlay_json: None,
        producer: None,
        slack_person_allowed: None,
        task_target: None,
        task_wait_checks: None,
        task_last_commit: None,
    }
}

fn unfinished_task_rows(task_id: &Uuid7, api_task_id: &Uuid7) -> Vec<AssignmentContextRow> {
    vec![
        AssignmentContextRow {
            durable_task_id: Some(task_id.clone()),
            task_title: Some("lint-fixer".to_owned()),
            status: Some("blocked".to_owned()),
            sequence: Some(2),
            answer_text: Some("ci/lint failed".to_owned()),
            task_target: Some(
                json!({
                    "kind": "existing_pr",
                    "repository": "acme/shop",
                    "repository_id": 41,
                    "number": 88,
                    "branch": "fix-lint",
                    "base": "main",
                    "head": "1".repeat(40),
                    "tree": "2".repeat(40),
                    "url": "https://github.com/acme/shop/pull/88"
                })
                .to_string(),
            ),
            task_wait_checks: Some(
                json!([{
                    "id": 9,
                    "name": "ci/lint",
                    "app": "github-actions",
                    "status": "completed",
                    "conclusion": "failure"
                }])
                .to_string(),
            ),
            task_last_commit: Some("3".repeat(40)),
            ..empty_row(ROW_KIND_UNFINISHED_TASK)
        },
        AssignmentContextRow {
            durable_task_id: Some(api_task_id.clone()),
            task_title: Some("triage-worker".to_owned()),
            status: Some("running".to_owned()),
            sequence: Some(1),
            answer_text: None,
            task_target: Some(r#"{"kind":"api_only"}"#.to_owned()),
            ..empty_row(ROW_KIND_UNFINISHED_TASK)
        },
    ]
}

fn all_branch_rows(
    turn_id: &Uuid7,
    task_id: &Uuid7,
    origin_id: &Uuid7,
    api_task_id: &Uuid7,
) -> Vec<AssignmentContextRow> {
    let ts_a = Timestamp::constant(1_767_225_601, 0);
    let ts_b = Timestamp::constant(1_767_225_602, 0);
    let mut rows = vec![
        AssignmentContextRow {
            compaction_document: Some(json!({"covered_through": 7})),
            compaction_watermark: Some(7),
            ..empty_row(ROW_KIND_COMPACTION)
        },
        AssignmentContextRow {
            turn_id: Some(turn_id.clone()),
            created_at: Some(ts_a.to_sqlx()),
            sequence: Some(9),
            actor: Some("steer:user_1".to_owned()),
            kind: Some("chat".to_owned()),
            status: Some("processed".to_owned()),
            failure_reason: None,
            request_json: Some(r#"{"message":"hi"}"#.to_owned()),
            answer_text: Some("hello".to_owned()),
            durable_task_id: Some(task_id.clone()),
            task_title: Some("nightly".to_owned()),
            ..empty_row(ROW_KIND_HISTORY_TURN)
        },
        AssignmentContextRow {
            turn_id: Some(turn_id.clone()),
            fencing_token: Some(2),
            sequence: Some(1),
            tool: Some("bash".to_owned()),
            status: Some("succeeded".to_owned()),
            arguments: Some(r#"{"cmd":"pwd"}"#.to_owned()),
            output: Some("/work".to_owned()),
            ..empty_row(ROW_KIND_HISTORY_CALL)
        },
        AssignmentContextRow {
            memory_fleet_id: Some(id(3)),
            writer_fleet_name: None,
            memory_key: Some("own".to_owned()),
            memory_content: Some("val".to_owned()),
            memory_category: Some("core".to_owned()),
            workspace_visible: Some(false),
            created_at: Some(ts_a.to_sqlx()),
            updated_at: Some(ts_b.to_sqlx()),
            ..empty_row(ROW_KIND_MEMORY)
        },
        AssignmentContextRow {
            memory_fleet_id: Some(id(4)),
            writer_fleet_name: Some("peer".to_owned()),
            memory_key: Some("shared".to_owned()),
            memory_content: Some("fact".to_owned()),
            memory_category: Some("daily".to_owned()),
            workspace_visible: Some(true),
            created_at: Some(ts_a.to_sqlx()),
            updated_at: Some(ts_b.to_sqlx()),
            ..empty_row(ROW_KIND_MEMORY)
        },
        AssignmentContextRow {
            share_overlay_json: Some(r#"{"child_lane_id":"c1"}"#.to_owned()),
            ..empty_row(ROW_KIND_SHARE_OVERLAY)
        },
        AssignmentContextRow {
            turn_id: Some(origin_id.clone()),
            actor: Some("slack:T1:U1".to_owned()),
            producer: Some("slack_mention".to_owned()),
            request_json: Some(r#"{"human_message":"ship"}"#.to_owned()),
            slack_person_allowed: Some(true),
            ..empty_row(ROW_KIND_ORIGIN_TURN)
        },
    ];
    rows.extend(unfinished_task_rows(task_id, api_task_id));
    rows
}

#[test]
#[expect(
    clippy::expect_used,
    reason = "unit test asserts decoded branches loudly"
)]
fn decode_rows_populates_all_seven_context_branches_in_order() {
    let turn_id = id(1);
    let task_id = id(2);
    let origin_id = id(5);
    let api_task_id = id(6);
    let folded = decode_rows(all_branch_rows(
        &turn_id,
        &task_id,
        &origin_id,
        &api_task_id,
    ))
    .expect("all seven branches decode cleanly");

    assert_eq!(folded.compaction_watermark, Some(7));
    assert_eq!(
        folded.compaction_document,
        Some(json!({"covered_through": 7}))
    );

    let turn = folded.history_turns.first();
    assert_eq!(turn.map(|t| &t.turn_id), Some(&turn_id));
    assert_eq!(
        turn.and_then(|t| t.durable_task_id.as_ref()),
        Some(&task_id)
    );
    assert_eq!(turn.and_then(|t| t.task_title.as_deref()), Some("nightly"));

    let call = folded.history_calls.first();
    assert_eq!(call.map(|c| c.tool.as_str()), Some("bash"));
    assert_eq!(call.map(|c| c.fencing_token), Some(2));

    let own_mem = folded.memory_entries.first();
    assert_eq!(
        own_mem.map(|m| m.record.visibility),
        Some(Visibility::Fleet)
    );
    assert_eq!(own_mem.map(|m| m.writer_fleet_name.as_str()), Some(""));
    let shared_mem = folded.memory_entries.get(1);
    assert_eq!(
        shared_mem.map(|m| m.record.visibility),
        Some(Visibility::Workspace)
    );
    assert_eq!(
        shared_mem.map(|m| m.writer_fleet_name.as_str()),
        Some("peer")
    );

    assert_eq!(folded.share_overlays, vec![r#"{"child_lane_id":"c1"}"#]);
    assert_eq!(folded.origin_turn.as_ref().map(|o| &o.id), Some(&origin_id));
    assert_eq!(
        folded.origin_turn.as_ref().map(|o| o.slack_person_allowed),
        Some(true)
    );

    assert_eq!(folded.unfinished_tasks.len(), 2);
    let pr = folded.unfinished_tasks.first().expect("pr unfinished task");
    assert_eq!(pr.durable_task_id, task_id.as_str());
    assert_eq!(pr.title, "lint-fixer");
    assert_eq!(pr.state, DurableTaskState::Blocked);
    assert_eq!(pr.generation, 2);
    assert_eq!(
        pr.pull_request,
        Some(DurableTaskCandidatePullRequest {
            repository: "acme/shop".to_owned(),
            number: 88,
            url: "https://github.com/acme/shop/pull/88".to_owned(),
        })
    );
    assert_eq!(pr.last_commit.as_deref(), Some("3".repeat(40).as_str()));
    assert_eq!(
        pr.checks,
        vec![DurableTaskCheck {
            id: 9,
            name: "ci/lint".to_owned(),
            app: "github-actions".to_owned(),
            status: "completed".to_owned(),
            conclusion: Some("failure".to_owned()),
        }]
    );
    assert_eq!(pr.last_answer.as_deref(), Some("ci/lint failed"));

    let api = folded.unfinished_tasks.get(1).expect("api unfinished task");
    assert_eq!(api.durable_task_id, api_task_id.as_str());
    assert_eq!(api.title, "triage-worker");
    assert_eq!(api.state, DurableTaskState::Running);
    assert_eq!(api.generation, 1);
    assert_eq!(api.pull_request, None);
    assert_eq!(api.checks, []);
    assert_eq!(api.last_commit, None);
    assert_eq!(api.last_answer, None);
}

#[test]
#[expect(
    clippy::expect_used,
    reason = "unit test asserts best-effort row filtering loudly"
)]
fn decode_rows_ignores_incomplete_best_effort_and_unknown_rows() {
    let rows = vec![
        empty_row(ROW_KIND_HISTORY_TURN),
        empty_row(ROW_KIND_HISTORY_CALL),
        empty_row(ROW_KIND_MEMORY),
        empty_row(ROW_KIND_SHARE_OVERLAY),
        empty_row(ROW_KIND_ORIGIN_TURN),
        empty_row("unexpected_kind"),
    ];
    let folded = decode_rows(rows).expect("best-effort incomplete rows degrade cleanly");
    assert!(folded.compaction_document.is_none());
    assert!(folded.compaction_watermark.is_none());
    assert_eq!(folded.history_turns.len(), 0);
    assert_eq!(folded.history_calls.len(), 0);
    assert_eq!(folded.memory_entries.len(), 0);
    assert_eq!(folded.share_overlays.len(), 0);
    assert!(folded.origin_turn.is_none());
    assert_eq!(folded.unfinished_tasks.len(), 0);
}

#[test]
#[expect(
    clippy::expect_used,
    reason = "unit test asserts fail-closed unfinished_task errors loudly"
)]
fn decode_rows_fails_closed_on_malformed_unfinished_task_rows() {
    let missing = decode_rows(vec![empty_row(ROW_KIND_UNFINISHED_TASK)])
        .err()
        .expect("missing required unfinished_task column must fail closed");
    assert_eq!(missing.code(), error_code::INTERNAL_DB_QUERY);

    let bad_state = decode_rows(vec![AssignmentContextRow {
        durable_task_id: Some(id(7)),
        task_title: Some("corrupt".to_owned()),
        status: Some("not_a_real_state".to_owned()),
        sequence: Some(1),
        task_target: Some(r#"{"kind":"api_only"}"#.to_owned()),
        ..empty_row(ROW_KIND_UNFINISHED_TASK)
    }])
    .err()
    .expect("unknown unfinished_task state must fail closed");
    assert_eq!(bad_state.code(), error_code::INTERNAL_DB_QUERY);

    let bad_generation = decode_rows(vec![AssignmentContextRow {
        durable_task_id: Some(id(8)),
        task_title: Some("negative-gen".to_owned()),
        status: Some("running".to_owned()),
        sequence: Some(-1),
        task_target: Some(r#"{"kind":"api_only"}"#.to_owned()),
        ..empty_row(ROW_KIND_UNFINISHED_TASK)
    }])
    .err()
    .expect("negative unfinished_task generation must fail closed");
    assert_eq!(bad_generation.code(), error_code::INTERNAL_DB_QUERY);
}
