//! The delegating fleet, end to end: installed from the corpus into a real
//! daemon, held by the Rust runner's real loop, spawning cross-turn async
//! subagent lanes with `invoke_subagent` on `loops.threads`, letting each research
//! child read the checked-out repository in its own sandbox and wake the parent
//! asynchronously on settle.
//!
//! Named `integration_*` like the rest of the live-service suite. The runner
//! builds its sandboxes in Firecracker microVMs, so it runs on a KVM host: the
//! CI kernel job (`make test-integration-kvm`).
#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test target: an unmet precondition should fail the test loudly, and a step \
              indexes the JSON it just read"
)]

use agentsfleetd::supervisor::Supervisor;
use guffbolt::Chunk;
use serde_json::{Value, json};

use crate::definition_code::greeter_origin;
use crate::definition_install::install_definition;
use crate::definition_run::{offered_catalog, run_event_from};
use crate::fake_model::{Asked, FakeModel, call, say};
use crate::https::Upstream;
use crate::integration_tool_trace::stored_trace;

const FLEET: &str = "delegating-triager";
const SCRIPT: &str = "greeter/greet.sh";
const SUITE: &str = "greeter/test.sh";
const SCRIPT_TASK: &str = "summarise greeter/greet.sh, with greeter/test.sh beside it";
const SUITE_TASK: &str = "summarise greeter/test.sh, with greeter/greet.sh beside it";
const SCRIPT_SUMMARY: &str = "greet.sh prints helo";
const SUITE_SUMMARY: &str = "test.sh expects hello and fails on helo";
const DELEGATED: &str = "Delegated script and suite inspection to two research subagents.";
const TRIAGE: &str =
    "greet.sh prints helo where test.sh expects hello; the greeting is one letter short";
const FILE_READ: &str = "file_read";
const INVOKE_SUBAGENT: &str = "invoke_subagent";
const SUCCEEDED: &str = "succeeded";
const MEMORY_GUIDANCE: &str = "Use memory_store with category core";

fn is_child(asked: &Asked) -> bool {
    asked.instructions.contains("## Subagent role")
}

fn triager(asked: &Asked) -> Vec<Chunk> {
    if is_child(asked) {
        let prompt = asked.user.first().map_or("", String::as_str);
        if asked.results.is_empty() {
            return vec![
                call("script", FILE_READ, json!({"path": SCRIPT})),
                call("suite", FILE_READ, json!({"path": SUITE})),
            ];
        }
        return if prompt.contains(SCRIPT_TASK) {
            vec![say(SCRIPT_SUMMARY)]
        } else {
            vec![say(SUITE_SUMMARY)]
        };
    }
    let last_user = asked.user.last().map_or("", String::as_str);
    if last_user.contains("[Source: subagent]") {
        return vec![say(TRIAGE)];
    }
    if asked.results.is_empty() {
        vec![
            call(
                "s1",
                INVOKE_SUBAGENT,
                json!({
                    "type_name": "research",
                    "role": "Script Reader",
                    "prompt": SCRIPT_TASK,
                    "workspace": "inherit"
                }),
            ),
            call(
                "s2",
                INVOKE_SUBAGENT,
                json!({
                    "type_name": "research",
                    "role": "Suite Reader",
                    "prompt": SUITE_TASK,
                    "workspace": "inherit"
                }),
            ),
        ]
    } else {
        vec![say(DELEGATED)]
    }
}

fn row(call: &Value) -> (String, String, String) {
    let text = |field: &str| {
        call[field]
            .as_str()
            .expect("a trace row's text field")
            .to_owned()
    };
    let number = text("call_id")
        .rsplit(':')
        .next()
        .expect("a fenced call id")
        .to_owned();
    (number, text("name"), text("status"))
}

/// Cross-turn async delegation: the parent spawns two read-only research
/// subagent lanes via `invoke_subagent` and ends its turn without polling.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_delegating_definition_roundtrip() {
    let mut supervisor = Supervisor::new();
    let scene = install_definition(&mut supervisor, FLEET, &[], None).await;
    let origins = tempfile::tempdir().expect("an origin directory");
    let origin = greeter_origin(origins.path());
    let upstream = Upstream::serve(Vec::new()).await;
    let (model, transcript) = FakeModel::deciding(triager);

    let settled = run_event_from(&scene, &scene.turn_id, &upstream, model, Some(origin)).await;

    assert_eq!(
        (settled.status.as_str(), settled.answer.as_str()),
        ("processed", DELEGATED)
    );
    let asked = transcript.asked();
    let root: Vec<&Asked> = asked.iter().filter(|turn| !is_child(turn)).collect();
    let mut offered = root[0].tools.clone();
    offered.sort_unstable();
    assert_eq!(
        offered,
        offered_catalog(false),
        "the root receives its full tool offer for the restricted fleet"
    );
    assert!(
        root[0].instructions.contains(MEMORY_GUIDANCE),
        "the root receives guidance for memory_store"
    );

    let trace = stored_trace(&scene)
        .await
        .expect("the report carried a trace");
    let mut rows: Vec<(String, String, String)> = trace["calls"]
        .as_array()
        .expect("the trace lists its calls")
        .iter()
        .map(row)
        .collect();
    rows.sort_by_key(|(number, _, _)| number.parse::<u64>().unwrap_or(u64::MAX));
    let count = |tool: &str| rows.iter().filter(|(_, name, _)| name == tool).count();
    assert_eq!(count(INVOKE_SUBAGENT), 2, "{trace}");
    assert!(
        rows.iter().all(|(_, _, status)| status == SUCCEEDED),
        "{trace}"
    );

    supervisor.shutdown().await;
    scene.cleanup().await;
}
