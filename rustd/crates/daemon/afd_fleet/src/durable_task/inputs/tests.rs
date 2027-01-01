//! Unit tests for folded chat-run `inputs::read` decoding and fail-closed guards.
#![expect(
    clippy::expect_used,
    reason = "unit tests assert decoded folded rows and errors loudly"
)]

use af_core::error_code;
use af_core::id::{ENTROPY_LEN, Uuid7};
use af_core::paging::Cursor;
use af_wire::durable_task::{DurableTaskInputAction, DurableTaskState};
use jiff::Timestamp;

use super::{
    ChatInputsReadRow, ROW_KIND_CANDIDATE, ROW_KIND_PENDING, ROW_KIND_RECOVERED, ROW_KIND_SOURCE,
    decode_chat_rows,
};

fn id(seed: u8) -> Uuid7 {
    Uuid7::encode(Timestamp::constant(1_767_225_600, 0), [seed; ENTROPY_LEN]).expect("uuid7")
}

fn empty_row(row_kind: &str) -> ChatInputsReadRow {
    ChatInputsReadRow {
        row_kind: row_kind.to_owned(),
        turn_id: None,
        actor: None,
        producer: None,
        request_json: None,
        slack_person_allowed: None,
        sequence: None,
        item_id: None,
        durable_task_id: None,
        generation: None,
        action: None,
        accepted_text: None,
        interpretation: None,
        response_text: None,
        title: None,
        state: None,
        target: None,
        wait_checks: None,
        last_commit: None,
        last_answer: None,
        checkpoint_available: None,
    }
}

fn valid_source_row() -> ChatInputsReadRow {
    ChatInputsReadRow {
        actor: Some("steer:user_1".to_owned()),
        producer: Some("steer".to_owned()),
        request_json: Some(r#"{"message":"ship release"}"#.to_owned()),
        slack_person_allowed: Some(false),
        ..empty_row(ROW_KIND_SOURCE)
    }
}

fn sample_chat_rows(
    source_id: &Uuid7,
    pending_a: &Uuid7,
    pending_probe: &Uuid7,
    task_id: &Uuid7,
    item_source: &Uuid7,
    item_pending: &Uuid7,
) -> Vec<ChatInputsReadRow> {
    vec![
        valid_source_row(),
        ChatInputsReadRow {
            turn_id: Some(pending_a.clone()),
            sequence: Some(11),
            producer: Some("steer".to_owned()),
            request_json: Some(r#"{"message":"also fix lint"}"#.to_owned()),
            ..empty_row(ROW_KIND_PENDING)
        },
        // Probe `(limit + 1)`-th row triggers `next_cursor` and is dropped before `human_inputs`.
        ChatInputsReadRow {
            turn_id: Some(pending_probe.clone()),
            sequence: Some(12),
            producer: Some("slack_mention".to_owned()),
            request_json: Some("not-valid-slack-json".to_owned()),
            ..empty_row(ROW_KIND_PENDING)
        },
        ChatInputsReadRow {
            turn_id: Some(source_id.clone()),
            producer: Some("steer".to_owned()),
            request_json: Some(r#"{"message":"ship release"}"#.to_owned()),
            item_id: Some(item_source.clone()),
            durable_task_id: Some(task_id.clone()),
            generation: Some(1),
            sequence: None,
            action: Some("new_work".to_owned()),
            accepted_text: Some("Ship release".to_owned()),
            interpretation: Some(String::new()),
            response_text: Some("Queued: Ship release".to_owned()),
            ..empty_row(ROW_KIND_RECOVERED)
        },
        ChatInputsReadRow {
            turn_id: Some(pending_a.clone()),
            producer: Some("steer".to_owned()),
            request_json: Some(r#"{"message":"also fix lint"}"#.to_owned()),
            item_id: Some(item_pending.clone()),
            durable_task_id: Some(task_id.clone()),
            generation: Some(2),
            sequence: Some(1),
            action: Some("steer".to_owned()),
            accepted_text: Some("Fix lint".to_owned()),
            interpretation: Some(String::new()),
            response_text: None,
            ..empty_row(ROW_KIND_RECOVERED)
        },
        ChatInputsReadRow {
            durable_task_id: Some(task_id.clone()),
            title: Some("release-task".to_owned()),
            state: Some("running".to_owned()),
            generation: Some(2),
            target: Some(r#"{"kind":"api_only"}"#.to_owned()),
            last_answer: Some("Running checks.".to_owned()),
            checkpoint_available: Some(true),
            ..empty_row(ROW_KIND_CANDIDATE)
        },
        empty_row("unknown_row_kind"),
    ]
}

#[test]
fn decode_chat_rows_assembles_all_four_branches_and_computes_next_cursor() {
    let source_id = id(1);
    let pending_a = id(2);
    let pending_probe = id(3);
    let task_id = id(4);
    let item_source = id(5);
    let item_pending = id(6);

    let rows = sample_chat_rows(
        &source_id,
        &pending_a,
        &pending_probe,
        &task_id,
        &item_source,
        &item_pending,
    );

    let decoded = decode_chat_rows(rows, &source_id, 1).expect("folded chat rows decode");
    assert_eq!(decoded.current_message.as_deref(), Some("ship release"));
    assert_eq!(
        decoded.next_cursor,
        Some(
            Cursor::Text {
                value: "11".to_owned(),
                id: pending_a.to_string(),
            }
            .to_string()
        )
    );
    let current_interp = decoded
        .current_interpretation
        .expect("current interpretation recovered");
    assert_eq!(current_interp.source_turn_id, source_id.as_str());
    assert_eq!(current_interp.items.len(), 1);
    let cur_item = current_interp.items.first().expect("source item");
    assert_eq!(cur_item.binding.item_id, item_source.as_str());
    assert!(!cur_item.binding.applies_here);
    assert_eq!(cur_item.binding.action, DurableTaskInputAction::NewWork);
    assert_eq!(
        cur_item.response_text.as_deref(),
        Some("Queued: Ship release")
    );

    assert_eq!(decoded.inputs.len(), 1);
    let human = decoded.inputs.first().expect("kept pending human");
    assert_eq!(human.source_turn_id, pending_a.as_str());
    assert_eq!(human.sequence, 11);
    assert_eq!(human.message, "also fix lint");
    let accepted = human.accepted.as_ref().expect("pending recovered");
    assert_eq!(
        accepted.items.first().map(|i| i.binding.item_id.as_str()),
        Some(item_pending.as_str())
    );
    assert_eq!(
        accepted.items.first().map(|i| i.binding.input_sequence),
        Some(Some(1))
    );

    assert_eq!(decoded.candidates.len(), 1);
    let cand = decoded.candidates.first().expect("unfinished candidate");
    assert_eq!(cand.durable_task_id, task_id.as_str());
    assert_eq!(cand.title, "release-task");
    assert_eq!(cand.state, DurableTaskState::Running);
    assert_eq!(cand.generation, 2);
    assert_eq!(cand.last_answer.as_deref(), Some("Running checks."));
    assert!(cand.checkpoint_available);
}

#[test]
fn decode_chat_rows_refuses_absent_source_and_preserves_slack_source_errors() {
    let source_id = id(10);
    let missing = decode_chat_rows(Vec::new(), &source_id, 10)
        .err()
        .expect("missing current_source returns NotFound");
    assert_eq!(missing.code(), error_code::DURABLE_TASK_NOT_FOUND);

    // Allowed Slack mention with malformed JSON preserves `INTERNAL_DB_QUERY`.
    let bad_slack = decode_chat_rows(
        vec![ChatInputsReadRow {
            actor: Some("slack:T1:U1".to_owned()),
            producer: Some("slack_mention".to_owned()),
            request_json: Some(r#"{"message":"no human_message"}"#.to_owned()),
            slack_person_allowed: Some(true),
            ..empty_row(ROW_KIND_SOURCE)
        }],
        &source_id,
        10,
    )
    .err()
    .expect("malformed allowed Slack mention fails with INTERNAL_DB_QUERY");
    assert_eq!(bad_slack.code(), error_code::INTERNAL_DB_QUERY);

    // Disallowed Slack mention yields `current_message = None` without failing on JSON.
    let disallowed_slack = decode_chat_rows(
        vec![ChatInputsReadRow {
            actor: Some("slack:T1:U1".to_owned()),
            producer: Some("slack_mention".to_owned()),
            request_json: Some("not-json".to_owned()),
            slack_person_allowed: Some(false),
            ..empty_row(ROW_KIND_SOURCE)
        }],
        &source_id,
        10,
    )
    .expect("disallowed Slack mention yields None current_message");
    assert_eq!(disallowed_slack.current_message, None);
}

#[test]
fn decode_chat_rows_fails_closed_when_any_branch_misses_required_columns() {
    let source_id = id(20);
    for kind in [
        ROW_KIND_SOURCE,
        ROW_KIND_PENDING,
        ROW_KIND_RECOVERED,
        ROW_KIND_CANDIDATE,
    ] {
        let mut rows = Vec::new();
        if kind != ROW_KIND_SOURCE {
            rows.push(valid_source_row());
        }
        rows.push(empty_row(kind));
        let err = decode_chat_rows(rows, &source_id, 10)
            .err()
            .expect("incomplete folded row must fail closed");
        assert_eq!(err.code(), error_code::INTERNAL_DB_QUERY, "kind={kind}");
    }
}
