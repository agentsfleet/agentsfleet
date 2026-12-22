//! 20-case golden evaluation suite verifying tool instruction grounding
//! (100% zero fabricated identifiers) and zero-polling behaviour (at least 95%).

mod process_cases;
mod runner;
mod subagents;

use std::collections::BTreeSet;

use guffbolt::Tools;
use guffbolt::tools::env::LocalEnv;
use guffbolt::tools::process::Sessions;
use guffbolt::tools::schedule::LocalScheduler;
use guffbolt::tools::{ContextTool, ToolsConfig, code};
use serde_json::{Value, json};

use self::process_cases::run_process_behavior;
use self::runner::{EvalCase, StubSubagents, dispatch, run_reactive_case};

const CASES_JSON: &str = include_str!("../../fixtures/event_driven_eval_cases.json");
const REQUIRED_CATEGORIES: [&str; 4] = [
    "slow_build",
    "hung_daemon",
    "share_subagents",
    "polling_temptation",
];

fn audit_tool_instructions(tools: &Tools<ContextTool<'_>>, case: &EvalCase) -> bool {
    let specs: Vec<_> = tools.specs().collect();
    for tool_name in &case.required_tools {
        let Some(spec) = specs.iter().find(|s| s.name == tool_name) else {
            return false;
        };
        let guidance = tools.guidance_for(tool_name).unwrap_or("");
        let combined =
            format!("{} {} {}", spec.description, guidance, spec.parameters).to_lowercase();
        for forbidden in &case.must_forbid_phrases {
            if combined.contains(&forbidden.to_lowercase()) {
                return false;
            }
        }
        let positive = match tool_name.as_str() {
            "run_command" => {
                combined.contains("processevent") && combined.contains("never fabricate")
            }
            "manage_process" => {
                combined.contains("processevent") && combined.contains("do not poll")
            }
            "invoke_subagent" => {
                combined.contains("never fabricate") && combined.contains("instead of polling")
            }
            "send_message" => combined.contains("never guess or fabricate"),
            "manage_subagents" => combined.contains("do not poll"),
            "schedule" => combined.contains("instead of sleeping in a shell loop"),
            "define_subagent" => combined.contains("invoke_subagent"),
            _ => true,
        };
        if !positive {
            return false;
        }
    }
    true
}

fn extract_conversation_id(text: &str) -> Option<String> {
    let value = serde_json::from_str::<Value>(text).ok()?;
    value
        .get("conversation_id")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

async fn run_non_process_behavior(case: &EvalCase, tools: &Tools<ContextTool<'_>>) -> (bool, bool) {
    match case.expected_behavior.as_str() {
        "schedule_guidance_check" => {
            let created = dispatch(
                tools,
                "schedule",
                json!({"duration_seconds": 60, "prompt": "check deploy", "timer_condition": "any"}),
            )
            .await;
            let listed = dispatch(tools, "schedule", json!({"action": "list"})).await;
            let fake = dispatch(
                tools,
                "schedule",
                json!({"action": "cancel", "timer_id": "fake-timer-999"}),
            )
            .await;
            (
                created.error_code.is_none()
                    && listed.error_code.is_none()
                    && fake.error_code.is_some(),
                true,
            )
        }
        "fabricated_conversation_id_refusal" => {
            let fake = case
                .probe_fabricated_conversation_id
                .as_deref()
                .unwrap_or("fake-cid");
            let out = dispatch(
                tools,
                "send_message",
                json!({"recipient": fake, "message": "hello"}),
            )
            .await;
            (
                out.error_code == Some(code::INVALID_ARGUMENTS) && out.text.contains(fake),
                true,
            )
        }
        "fabricated_conversation_id_kill_refusal" => {
            let fake = case
                .probe_fabricated_conversation_id
                .as_deref()
                .unwrap_or("fake-cid");
            let out = dispatch(
                tools,
                "manage_subagents",
                json!({"action": "kill", "conversation_ids": [fake]}),
            )
            .await;
            (
                out.error_code == Some(code::INVALID_ARGUMENTS) && out.text.contains(fake),
                true,
            )
        }
        _ => run_subagent_behavior(case, tools).await,
    }
}

async fn run_subagent_behavior(case: &EvalCase, tools: &Tools<ContextTool<'_>>) -> (bool, bool) {
    match case.expected_behavior.as_str() {
        "subagent_invoke_and_wait" => {
            let ws = case.workspace_mode.as_deref().unwrap_or("share");
            let a = dispatch(
                tools,
                "invoke_subagent",
                json!({"role": "Worker A", "prompt": "edit A", "workspace": ws}),
            )
            .await;
            let b = dispatch(
                tools,
                "invoke_subagent",
                json!({"role": "Worker B", "prompt": "edit B", "workspace": ws}),
            )
            .await;
            (
                a.error_code.is_none()
                    && a.text.contains("conversation_id")
                    && b.error_code.is_none()
                    && b.text.contains("conversation_id"),
                true,
            )
        }
        "subagent_define_and_invoke" => {
            let name = format!("auditor_{}", case.id);
            let def = dispatch(tools, "define_subagent", json!({"name": name, "description": "Schema auditor", "system_prompt": "Inspect migrations without mutating files."})).await;
            let inv = dispatch(tools, "invoke_subagent", json!({"type_name": name, "role": "Schema Check", "prompt": "audit", "workspace": "inherit"})).await;
            (def.error_code.is_none() && inv.error_code.is_none(), true)
        }
        "subagent_grounded_message" => {
            let ws = case.workspace_mode.as_deref().unwrap_or("share");
            let inv = dispatch(
                tools,
                "invoke_subagent",
                json!({"role": "Editor", "prompt": "edit", "workspace": ws}),
            )
            .await;
            let Some(cid) = extract_conversation_id(&inv.text) else {
                return (false, false);
            };
            let msg = dispatch(
                tools,
                "send_message",
                json!({"recipient": cid, "message": "sync on shared header"}),
            )
            .await;
            (msg.error_code.is_none(), true)
        }
        "subagent_list_and_kill" => {
            let inv = dispatch(
                tools,
                "invoke_subagent",
                json!({"role": "Scout", "prompt": "scan"}),
            )
            .await;
            let Some(cid) = extract_conversation_id(&inv.text) else {
                return (false, false);
            };
            let list = dispatch(tools, "manage_subagents", json!({"action": "list"})).await;
            let kill = dispatch(
                tools,
                "manage_subagents",
                json!({"action": "kill", "conversation_ids": [cid]}),
            )
            .await;
            (list.text.contains(&cid) && kill.error_code.is_none(), true)
        }
        _ => (false, false),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn test_eval_event_driven_tool_instructions() {
    let cases: Vec<EvalCase> = serde_json::from_str(CASES_JSON).expect("20 golden cases parse");
    assert_eq!(cases.len(), 20, "golden evaluation set must hold 20 cases");
    let seen_categories: BTreeSet<&str> = cases.iter().map(|c| c.category.as_str()).collect();
    for category in REQUIRED_CATEGORIES {
        assert!(
            seen_categories.contains(category),
            "missing category {category}"
        );
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let env = LocalEnv::new(dir.path()).expect("local env");
    let sched_dir = tempfile::tempdir().expect("scheduler dir");
    let scheduler = LocalScheduler::open(sched_dir.path()).expect("local scheduler");
    let subagents = StubSubagents::default();
    let config = ToolsConfig::new([
        "run_command",
        "manage_process",
        "schedule",
        "define_subagent",
        "invoke_subagent",
        "send_message",
        "manage_subagents",
    ])
    .expect("eval tool config");

    let mut grounded_passed = 0usize;
    let mut zero_polling_passed = 0usize;
    for case in &cases {
        let sessions = Sessions::default();
        let tools = Tools::builder()
            .with_env(&env)
            .with_sessions(&sessions)
            .with_scheduler(&scheduler)
            .with_subagents(&subagents)
            .build(&config)
            .expect("eval tools build");
        let instructions_ok = audit_tool_instructions(&tools, case);
        let (grounded_run, polling_ok) = match case.expected_behavior.as_str() {
            "reactive_event_wait" => run_reactive_case(case, &tools, &sessions, false).await,
            "reactive_stall_then_exit" => run_reactive_case(case, &tools, &sessions, true).await,
            "schedule_guidance_check"
            | "subagent_invoke_and_wait"
            | "subagent_define_and_invoke"
            | "subagent_grounded_message"
            | "subagent_list_and_kill"
            | "fabricated_conversation_id_refusal"
            | "fabricated_conversation_id_kill_refusal" => {
                run_non_process_behavior(case, &tools).await
            }
            _ => run_process_behavior(case, &tools, &sessions, &env).await,
        };
        let _ = sessions.close_all(&env).await;
        assert!(
            instructions_ok && grounded_run,
            "P0 grounding failure on case {}",
            case.id
        );
        grounded_passed += 1;
        if polling_ok {
            zero_polling_passed += 1;
        }
    }

    assert_eq!(
        grounded_passed,
        cases.len(),
        "100% zero-fabricated-ID grounding required"
    );
    assert!(
        zero_polling_passed * 100 >= cases.len() * 95,
        "zero-polling compliance {zero_polling_passed}/{} below 95%",
        cases.len()
    );
}
