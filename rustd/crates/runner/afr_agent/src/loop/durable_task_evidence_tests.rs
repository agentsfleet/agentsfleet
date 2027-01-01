use super::{Message, completed_group};
use guffbolt::{Call, Replay};
use serde_json::{Value, json};

fn issued(calls: &[(&str, &str)]) -> Message {
    Message::Assistant {
        text: String::new(),
        calls: calls
            .iter()
            .map(|(id, name)| Call {
                id: (*id).to_owned(),
                name: (*name).to_owned(),
                arguments: json!({}),
            })
            .collect(),
        replay: Replay::default(),
    }
}

#[test]
fn results_are_attributed_by_id_only_when_the_issuing_step_identifies_the_tool() {
    let evidence = completed_group(&[
        Message::tool_result("orphan", "restored output"),
        issued(&[
            ("a", "first"),
            ("b", "second"),
            ("shared", "first"),
            ("shared", "second"),
            ("", "unnamed_id"),
            ("unnamed_tool", ""),
            ("older", "older_tool"),
        ]),
        Message::tool_result("b", "second result"),
        Message::tool_result("a", "first result"),
        Message::tool_result("a", "already consumed"),
        Message::tool_result("shared", "ambiguous result"),
        Message::tool_result("", "missing ID"),
        Message::tool_result("unnamed_tool", "missing tool name"),
        issued(&[("a", "next_step")]),
        Message::tool_result("older", "old step's orphan"),
        Message::tool_result("a", "new result"),
    ]);
    let results: Vec<_> = evidence
        .iter()
        .filter(|row| row.get("role") == Some(&json!("tool")))
        .map(|row| {
            (
                row.get("name").and_then(Value::as_str),
                row.get("output").and_then(Value::as_str),
            )
        })
        .collect();
    assert_eq!(
        results,
        [
            (None, Some("restored output")),
            (Some("second"), Some("second result")),
            (Some("first"), Some("first result")),
            (None, Some("already consumed")),
            (None, Some("ambiguous result")),
            (None, Some("missing ID")),
            (None, Some("missing tool name")),
            (None, Some("old step's orphan")),
            (Some("next_step"), Some("new result")),
        ]
    );
}
