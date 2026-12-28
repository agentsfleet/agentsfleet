//! Unit tests for `AssignmentContextRow` decoding across all 6 `UNION ALL` branches.

use af_core::id::{ENTROPY_LEN, Uuid7};
use af_wire::memory::Visibility;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use serde_json::json;

use super::{
    AssignmentContextRow, ROW_KIND_COMPACTION, ROW_KIND_HISTORY_CALL, ROW_KIND_HISTORY_TURN,
    ROW_KIND_MEMORY, ROW_KIND_ORIGIN_TURN, ROW_KIND_SHARE_OVERLAY, decode_rows,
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
    }
}

fn all_branch_rows(
    turn_id: &Uuid7,
    task_id: &Uuid7,
    origin_id: &Uuid7,
) -> Vec<AssignmentContextRow> {
    let ts_a = Timestamp::constant(1_767_225_601, 0);
    let ts_b = Timestamp::constant(1_767_225_602, 0);
    vec![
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
    ]
}

#[test]
fn decode_rows_populates_all_six_context_branches_in_order() {
    let turn_id = id(1);
    let task_id = id(2);
    let origin_id = id(5);
    let folded = decode_rows(all_branch_rows(&turn_id, &task_id, &origin_id));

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
}

#[test]
fn decode_rows_ignores_incomplete_and_unknown_rows() {
    let rows = vec![
        empty_row(ROW_KIND_HISTORY_TURN),
        empty_row(ROW_KIND_HISTORY_CALL),
        empty_row(ROW_KIND_MEMORY),
        empty_row(ROW_KIND_SHARE_OVERLAY),
        empty_row(ROW_KIND_ORIGIN_TURN),
        empty_row("unexpected_kind"),
    ];
    let folded = decode_rows(rows);
    assert!(folded.compaction_document.is_none());
    assert!(folded.compaction_watermark.is_none());
    assert_eq!(folded.history_turns.len(), 0);
    assert_eq!(folded.history_calls.len(), 0);
    assert_eq!(folded.memory_entries.len(), 0);
    assert_eq!(folded.share_overlays.len(), 0);
    assert!(folded.origin_turn.is_none());
}
