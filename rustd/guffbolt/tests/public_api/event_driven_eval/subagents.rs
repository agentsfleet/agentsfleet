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
    let invoke = json!({"role": "Scout", "prompt": "Read the example"});
    let message = json!({"recipient": "test-conversation", "message": "check progress"});
    let fields = [
        ("define_subagent", &define, "name", json!("   ")),
        (
            "define_subagent",
            &define,
            "description",
            json!("reviews\0"),
        ),
        (
            "define_subagent",
            &define,
            "system_prompt",
            json!("check\0"),
        ),
        ("invoke_subagent", &invoke, "type_name", json!("   ")),
        ("invoke_subagent", &invoke, "role", json!("scout\0")),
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
            json!({"role": role, "prompt": "Read the example"}),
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
        (
            json!({"action": "kill_all", "starting_after": "019a42b0"}),
            "starting_after is only accepted when action is list",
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
        json!({"items": [], "next_cursor": null})
    );
}

// Value: protects=the model can reach every subagent it started; fails_when=the
// cursor a page names is not handed to the backend; seam=the tool's answers.
#[tokio::test]
async fn manage_subagents_reads_the_rest_of_a_list_from_the_cursor_a_page_names() {
    let backend = StubSubagents::default();
    let tools = tools(&backend);
    for role in ["First", "Second", "Third"] {
        let launch = json!({"role": role, "prompt": "Read the example"});
        dispatch(&tools, "invoke_subagent", launch).await;
    }
    let mut roles = Vec::new();
    let mut ask = json!({"action": "list"});
    for _page in 0..2 {
        let listed = dispatch(&tools, "manage_subagents", ask).await;
        let page: Value = serde_json::from_str(&listed.text).expect("a page");
        let items = page.get("items").and_then(Value::as_array).expect("items");
        roles.extend(items.iter().filter_map(|item| item.get("role")).cloned());
        ask = json!({"action": "list", "starting_after": page.get("next_cursor")});
    }

    assert_eq!(roles, ["Third", "Second", "First"]);
    assert_eq!(
        ask.get("starting_after"),
        Some(&Value::Null),
        "the last page names no cursor"
    );
}

// Value: protects=the model can hand a subagent a long brief and stop as many
// as it started in one call; fails_when=the tool refuses either for its size;
// seam=the tools' own checks, before the backend that knows the text ceiling.
#[tokio::test]
async fn subagent_tools_take_long_text_and_stop_any_number_in_one_call() {
    let backend = StubSubagents::default();
    let tools = tools(&backend);
    let long = "確".repeat(100_000);
    let role = json!({"name": "a".repeat(2_000), "description": long, "system_prompt": long});
    let saved = dispatch(&tools, "define_subagent", role).await;
    assert_eq!(saved.error_code, None, "{}", saved.text);

    let mut started = Vec::new();
    for _ in 0..100 {
        let launch = json!({"role": "r".repeat(2_000), "prompt": long});
        let launched = dispatch(&tools, "invoke_subagent", launch).await;
        let lane: Value = serde_json::from_str(&launched.text).expect("a lane");
        started.push(lane.get("conversation_id").cloned().expect("its id"));
    }
    let tell = json!({"recipient": started.first(), "message": long});
    let told = dispatch(&tools, "send_message", tell).await;
    assert_eq!(told.error_code, None, "{}", told.text);

    let kill = json!({"action": "kill", "conversation_ids": started});
    let killed = dispatch(&tools, "manage_subagents", kill).await;
    assert_eq!(killed.error_code, None, "{}", killed.text);
    let left = dispatch(&tools, "manage_subagents", json!({"action": "list"})).await;
    assert_eq!(left.text, r#"{"items":[],"next_cursor":null}"#);
}
