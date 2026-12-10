//! Validation at the subagent tool boundary, using the eval's in-memory backend.

use super::*;

fn tools(backend: &StubSubagents) -> Tools<ContextTool<'_>> {
    let config = ToolsConfig::new([
        "define_subagent",
        "invoke_subagent",
        "manage_subagents",
        "send_message",
    ])
    .expect("subagent tools");
    Tools::builder()
        .with_subagents(backend)
        .build(&config)
        .expect("tools with subagent backend")
}

#[tokio::test]
async fn subagent_tools_refuse_invalid_fields_without_calling_the_backend() {
    let backend = StubSubagents::default();
    let tools = tools(&backend);
    let define = json!({"name": "example", "description": "Reviews output", "system_prompt": "Check the result"});
    let invoke = json!({"type_name": "research", "role": "Scout", "prompt": "Read the example"});
    let message = json!({"recipient": "test-conversation", "message": "check progress"});
    let fields = [
        ("define_subagent", &define, "name", json!("   ")),
        (
            "define_subagent",
            &define,
            "description",
            json!("a".repeat(513)),
        ),
        (
            "define_subagent",
            &define,
            "system_prompt",
            json!("check\0"),
        ),
        ("invoke_subagent", &invoke, "type_name", json!("   ")),
        ("invoke_subagent", &invoke, "role", json!("a".repeat(129))),
        ("invoke_subagent", &invoke, "prompt", json!("read\0")),
        ("invoke_subagent", &invoke, "model", json!("   ")),
        ("send_message", &message, "recipient", json!("   ")),
        ("send_message", &message, "message", json!("check\0")),
    ];
    for (tool, fixture, field, invalid) in fields {
        let mut args = fixture.clone();
        args.as_object_mut()
            .expect("arguments")
            .insert(field.to_owned(), invalid);
        let refused = dispatch(&tools, tool, args).await;
        assert_eq!(refused.error_code, Some(code::INVALID_ARGUMENTS));
        assert!(
            refused
                .text
                .starts_with(&format!("[invalid_arguments] {field} must be")),
            "{}",
            refused.text
        );
    }

    let defined = dispatch(&tools, "define_subagent", define).await;
    assert_eq!(
        defined.error_code, None,
        "invalid definitions must leave the role available"
    );
    let mut valid = invoke;
    valid
        .as_object_mut()
        .expect("arguments")
        .insert("model".to_owned(), json!(" example-model "));
    let invoked = dispatch(&tools, "invoke_subagent", valid).await;
    assert_eq!(invoked.error_code, None);
    assert_eq!(
        extract_conversation_id(&invoked.text).as_deref(),
        Some("019a42b0-0000-7000-8000-000000000001")
    );
}

#[tokio::test]
async fn manage_subagents_refuses_invalid_kill_targets_and_kill_all_clears_live_lanes() {
    let backend = StubSubagents::default();
    let tools = tools(&backend);
    for role in ["First", "Second"] {
        let launched = dispatch(
            &tools,
            "invoke_subagent",
            json!({"type_name": "research", "role": role, "prompt": "Read the example"}),
        )
        .await;
        assert_eq!(launched.error_code, None);
    }
    let invalid = [
        (
            json!({"action": "list", "conversation_ids": []}),
            "conversation_ids is only accepted when action is kill",
        ),
        (
            json!({"action": "kill_all", "conversation_ids": []}),
            "conversation_ids is only accepted when action is kill",
        ),
        (json!({"action": "kill"}), "conversation_ids"),
        (
            json!({"action": "kill", "conversation_ids": []}),
            "conversation_ids",
        ),
        (
            json!({"action": "kill", "conversation_ids": ["  "]}),
            "conversation_ids",
        ),
    ];
    for (args, reason) in invalid {
        let refused = dispatch(&tools, "manage_subagents", args).await;
        assert_eq!(refused.error_code, Some(code::INVALID_ARGUMENTS));
        assert!(
            refused
                .text
                .starts_with(&format!("[invalid_arguments] {reason}")),
            "{}",
            refused.text
        );
    }

    let killed = dispatch(&tools, "manage_subagents", json!({"action": "kill_all"})).await;
    assert_eq!(killed.error_code, None);
    assert_eq!(
        serde_json::from_str::<Value>(&killed.text).expect("kill count"),
        json!({"killed_count": 2})
    );
    let listed = dispatch(&tools, "manage_subagents", json!({"action": "list"})).await;
    assert_eq!(listed.error_code, None);
    assert_eq!(
        serde_json::from_str::<Value>(&listed.text).expect("lane list"),
        json!({"subagents": []})
    );
}
