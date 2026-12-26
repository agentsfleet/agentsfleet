//! What a finished tool call publishes: its outcome, output edges and changes.

use super::*;

#[test]
fn test_published_completed_carries_outcome() {
    use af_wire::tool_trace::ToolCallStatus;
    let frame = ActivityFrame::ToolCallCompleted(ToolCallCompleted {
        name: Cow::Borrowed(TOOL),
        ms: 2,
        call_id: Cow::Borrowed(RUNNER_CALL),
        status: ToolCallStatus::Failed,
        output_head: Some(Cow::Borrowed("error: denied")),
        output_tail: Some(Cow::Borrowed("exit")),
        output_line_count: Some(40),
        exit_code: Some(2),
        sources: Vec::new(),
        changes: Vec::new(),
    });
    let value = published(&frame);
    assert_eq!(value["kind"], "tool_call_completed");
    assert_eq!(value["status"], "failed");
    assert_eq!(value["output_head"], "error: denied");
    assert_eq!(value["output_tail"], "exit");
    assert_eq!(value["output_line_count"], 40);
    assert_eq!(value["exit_code"], 2);

    let [.., completed, _chunk] = every_frame(RUNNER_CALL);
    let bare = published(&completed);
    assert_eq!(bare["status"], "succeeded");
    for absent in [
        "output_head",
        "output_tail",
        "output_line_count",
        "exit_code",
        "changes",
    ] {
        assert!(
            bare.get(absent).is_none(),
            "no {absent} is invented: {bare}"
        );
    }
}

#[test]
fn a_published_edit_carries_each_files_counts() {
    use af_wire::tool_trace::{FileChange, ToolCallStatus};
    let frame = ActivityFrame::ToolCallCompleted(ToolCallCompleted {
        name: Cow::Borrowed("apply_patch"),
        ms: 2,
        call_id: Cow::Borrowed(RUNNER_CALL),
        status: ToolCallStatus::Succeeded,
        output_head: None,
        output_tail: None,
        output_line_count: Some(3),
        exit_code: None,
        sources: Vec::new(),
        changes: vec![FileChange {
            path: Cow::Borrowed("src/a.rs"),
            added: 24,
            removed: 8,
        }],
    });
    let value = published(&frame);
    assert_eq!(
        value["changes"],
        serde_json::json!([{"path": "src/a.rs", "added": 24, "removed": 8}])
    );
}
