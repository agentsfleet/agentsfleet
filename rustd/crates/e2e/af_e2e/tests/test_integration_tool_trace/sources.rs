//! Page sources persist through both of the dashboard's history reads.

use agentsfleetd::supervisor::Supervisor;
use serde_json::{Value, json};

use crate::tail::run;
use crate::test_integration_tool_call_details::{post_records, record};
use crate::wire::field;

use super::{settle_with, tenant_get, tenant_reader, trace};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_redirected_fetch_keeps_its_source_after_a_reload() {
    Box::pin(page_sources_after_reload(
        "web_fetch",
        json!({"url":"https://docs.example.test/page"}),
        json!([{"url":"https://docs.example.test/page"},{"url":"https://support.example.test"}]),
    ))
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_browser_click_keeps_its_source_after_a_reload() {
    Box::pin(page_sources_after_reload(
        "browser",
        json!({"action":"click","target":"e1"}),
        json!([{"url":"https://docs.example.test/next","title":"Next page"}]),
    ))
    .await;
}

async fn page_sources_after_reload(tool: &str, arguments: Value, sources: Value) {
    let mut supervisor = Supervisor::new();
    let (scene, token) = tenant_reader(&mut supervisor).await;
    let http = reqwest::Client::new();
    let (id, fence) = run(&scene).await;
    let mut item = record(1, "Guide");
    item["tool"] = json!(tool);
    item["arguments"] = arguments.clone();
    item["sources"] = sources.clone();
    let (status, _) = post_records(&http, &scene, (&id, fence), &[item]).await;
    assert_eq!(status, 200);
    let mut compact = trace(1);
    compact["calls"][0]["name"] = json!(tool);
    compact["calls"][0]["arguments"] = arguments;
    compact["sources_in_items"] = json!(true);
    settle_with(&scene, (id, fence), compact).await;
    let path = format!(
        "/v1/workspaces/{}/fleets/{}/turns/{}",
        scene.workspace, scene.fleet, scene.turn_id
    );
    let thread = tenant_get(&http, &scene, &token, &path).await;
    let detail = tenant_get(&http, &scene, &token, &format!("{path}/items/{fence}:1")).await;
    assert_eq!(field(&thread, "tool_calls")["calls"][0]["sources"], sources);
    assert!(
        field(&thread, "tool_calls")
            .get("sources_in_items")
            .is_none()
    );
    assert_eq!(detail["sources"], sources);
    supervisor.shutdown().await;
    scene.cleanup().await;
}
