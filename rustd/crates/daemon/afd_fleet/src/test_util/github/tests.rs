//! What the scripted server says for a test that waited on it in vain.

use serde_json::json;

use super::Server;

// Value: protects=a test that times out on the scripted server names the
// requests it still waits for and whether the listener is alive, so the
// failure reads as its cause; fails_when=the evidence drops an unmet request,
// misnames a history read, or reports a live listener as stopped; seam=the
// server's own account of its script, before any request arrives.
#[tokio::test]
async fn a_waiting_server_names_what_is_still_scripted() {
    let read =
        json!({"fixture_request": {"method": "GET", "path": "/repos/example/linkwarden/pulls/7"}});
    let server = Server::start(vec![read, json!({})]).await;

    let evidence = server.evidence();

    assert!(evidence.contains("GitHub received []"), "{evidence}");
    assert!(
        evidence.contains("GET /repos/example/linkwarden/pulls/7"),
        "{evidence}"
    );
    assert!(evidence.contains("POST /graphql (history)"), "{evidence}");
    assert!(evidence.contains("listener stopped: false"), "{evidence}");
    assert_eq!(server.pending(), 2);
    let shown = format!("{server:?}");
    assert!(shown.starts_with("Server { address: 127.0.0.1:"), "{shown}");
}
