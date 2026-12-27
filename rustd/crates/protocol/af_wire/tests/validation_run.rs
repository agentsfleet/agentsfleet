//! A fleet run's required fields: the fleet's name, the history it carries,
//! whether the parked sandbox resumes, whether input waits, and whose work it is.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test target: a run that will not decode is an unmet precondition"
)]

use af_wire::run::RunPayload;

/// The run the daemon sends today.
const RUN: &str = r#"{"run_id":"l","fencing_token":1,"run_expires_at":"1970-01-01T00:00:00.000Z",
        "event":{"turn_id":"e","fleet_id":"f","workspace_id":"w","actor":"a",
        "event_type":"chat","request_json":"{}","created_at":"1970-01-01T00:00:00.000Z"},
        "policy":{"network_policy":{},
        "tools":[],"secrets_map":null,"mintable":[],"provider":"p","api_key":"k",
        "inference_host":"h","base_url":null,"repository_binding":null,
        "context":{"memory_checkpoint_every":1,
        "stage_chunk_threshold":0.5,"model":"m","context_cap_tokens":0}},
        "name":"support-triage","history":[],"resume_park":false,"resume_from_checkpoint":false,"inputs_waiting":true,
        "owner":{"kind":"fleet","fleet_id":"f"}}"#;

/// Earlier turns round-trip in order, each with its sequence and, when its
/// run made any, its calls.
#[test]
fn test_run_history_round_trips() {
    let upload = serde_json::json!({
        "id": "019a0000-0000-7000-8000-000000000001",
        "name": "shot.png",
        "media_type": "image/png",
        "size_bytes": 42,
        "sha256": "deadbeef",
        "url": "https://r2.example.test/obj"
    });
    let turns = serde_json::json!([
        {"sequence": 1, "actor": "steer:fixture", "event_type": "chat", "message": "m1",
            "uploads": [upload], "answer": "a1"},
        {"sequence": 2, "actor": "machine", "event_type": "chat", "message": "m2", "calls": [{"call_id": "4:1", "tool": "shell",
            "arguments": {"command": "ls"}, "output": "a.txt", "status": "succeeded"}],
            "answer": "a2"},
    ]);
    let current_upload = serde_json::json!([{
        "id": "019a0000-0000-7000-8000-000000000002",
        "media_type": "application/pdf",
        "size_bytes": 128,
        "sha256": "cafebabe"
    }]);
    let carried = RUN.replace(
        r#""history":[]"#,
        &format!(r#""history":{turns},"uploads":{current_upload}"#),
    );
    let payload: RunPayload<'_> = serde_json::from_str(&carried).unwrap();
    let encoded = serde_json::to_value(&payload).unwrap();
    assert_eq!(encoded["history"], turns);
    assert_eq!(encoded["uploads"], current_upload);
}
