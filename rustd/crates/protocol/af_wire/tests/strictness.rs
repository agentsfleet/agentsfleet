//! What the wire layer refuses.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test target: failing loudly on a malformed payload is the correct outcome"
)]

use af_wire::activity::ActivityRequest;
use af_wire::credentials::{MintCredentialRequest, MintCredentialResponse};
use af_wire::memory::{MemoryCaptureResponse, MemoryLoadResponse, MemoryPushRequest};
use af_wire::protocol::{HeartbeatAckResponse, UsageAckResponse};
use af_wire::report::{ReportRequest, ReportResponse};
use af_wire::runner::{HeartbeatRequest, HeartbeatResponse, SelfResponse};
use af_wire::tool_detail::{ToolCallRecordsRequest, ToolCallRecordsStored};
use af_wire::{protocol::Down, run::TaggedRun};
use serde_json::Value;

/// A complete, well-formed `Down` — grown by `test_daemon_payload_with_unknown_field_decodes`.
const WELL_FORMED_RUN: &str = r#"{"type":"run","run":{"kind":"fleet","run_id":"run_id","fencing_token":504,"run_expires_at":"1970-01-01T00:00:00.931Z","event":{"turn_id":"turn_id","fleet_id":"fleet_id","workspace_id":"workspace_id","actor":"actor","event_type":"chat","request_json":"request_json","created_at":"1970-01-01T00:00:00.426Z"},"policy":{"network_policy":{},"tools":["tools"],"secrets_map":{"secrets_map":"secrets_map"},"mintable":[{"name":"name","app":"app"}],"provider":"provider","api_key":"api_key","inference_host":"inference_host","base_url":"base_url","repository_binding":{"repositories":["repositories"],"access":"read","bases":{"repositories":"main"}},"context":{"memory_checkpoint_every":26,"stage_chunk_threshold":0.75,"model":"model","context_cap_tokens":499}},"name":"support-triage","history":[],"resume_park":false,"resume_from_checkpoint":false,"inputs_waiting":true,"owner":{"kind":"fleet","fleet_id":"fleet_id"}}}"#;

/// Whether a body decodes into one runner-bound reply type.
type Decodes = fn(&[u8]) -> bool;

/// A runner-written body type's refusal of a body, rendered; `None` if it decoded.
type Refusal = fn(&[u8]) -> Option<String>;

/// The key a newer daemon might add; no type in this crate carries it.
const FUTURE: &str = "future";

/// Adds [`FUTURE`] to the object at `pointer` inside `document`.
fn grow(document: &mut Value, pointer: &str) {
    let object = document.pointer_mut(pointer).and_then(Value::as_object_mut);
    assert!(object.is_some(), "{pointer} names an object in the fixture");
    object.unwrap().insert(FUTURE.to_owned(), Value::from(1));
}

/// Additional nested run metadata preserves the declared fields.
/// The enclosing session message remains closed to unknown fields.
#[test]
fn test_daemon_payload_with_unknown_field_decodes() {
    let mut document: Value = serde_json::from_str(WELL_FORMED_RUN).unwrap();
    for pointer in [
        "/run",
        "/run/event",
        "/run/policy",
        "/run/policy/network_policy",
        "/run/policy/mintable/0",
        "/run/policy/repository_binding",
        "/run/policy/context",
    ] {
        grow(&mut document, pointer);
    }
    let grown = serde_json::to_vec(&document).unwrap();

    let decoded = serde_json::from_slice::<Down<'_>>(&grown).unwrap();

    let Down::Run {
        run: TaggedRun::Fleet(run),
    } = decoded
    else {
        panic!("the fixture assigns fleet work");
    };
    assert_eq!(run.fencing_token, 504);
}

/// The assigned policy, as every reply that carries it spells it, with a key
/// no build knows.
const GROWN_POLICY: &str = r#"{
  "sandbox_tier": "firecracker",
  "network_policy": "allow_all",
  "registry_allowlist": [],
  "worker_count": 1,
  "future": 1,
  "durable_tasks_enabled": true
}"#;

/// Every other reply the runner reads accepts a key it does not carry.
///
/// Each row is a non-capturing closure, so the table is one array of function
/// pointers rather than a test per type that drifts as the list grows.
#[test]
fn test_every_runner_bound_reply_accepts_an_unknown_field() {
    let cases = policy_carrying_replies()
        .into_iter()
        .chain(run_verb_replies());

    for (name, body, decodes) in cases {
        assert!(
            decodes(body.as_bytes()),
            "the {name} reply refused a key it does not carry"
        );
    }
}

/// The replies that carry the assigned policy, grown at both levels by
/// [`GROWN_POLICY`] as well as at their own.
fn policy_carrying_replies() -> [(&'static str, String, Decodes); 3] {
    let heartbeat = format!(
        r#"{{"status":"ok","assigned_policy":{GROWN_POLICY},"degraded":false,"degraded_reason":null,"selftest_requested":false,"release_parked":[],"future":1}}"#
    );
    let heartbeat_ack = format!(
        r#"{{"heartbeat_expires_at":"1970-01-01T00:00:45.000Z","cancel_attempts":[],"policy":{heartbeat},"future":1}}"#
    );
    let own = format!(
        r#"{{"id":"r","status":"active","host_id":"h","sandbox_tier":"firecracker","last_seen_at":"1970-01-01T00:00:00.001Z","assigned_policy":{GROWN_POLICY},"achievable":null,"degraded":false,"degraded_reason":null,"future":1}}"#
    );
    [
        ("heartbeat", heartbeat, |b| {
            serde_json::from_slice::<HeartbeatResponse<'_>>(b).is_ok()
        }),
        ("heartbeat_ack", heartbeat_ack, |b| {
            serde_json::from_slice::<HeartbeatAckResponse<'_>>(b).is_ok()
        }),
        ("self", own, |b| {
            serde_json::from_slice::<SelfResponse<'_>>(b).is_ok()
        }),
    ]
}

/// The replies to the verbs a runner makes while it holds a run.
fn run_verb_replies() -> [(&'static str, String, Decodes); 6] {
    [
        (
            "load",
            r#"{"memory":[{"key":"k","content":"c","category":"core","future":1}],"future":1}"#
                .to_owned(),
            |b| serde_json::from_slice::<MemoryLoadResponse<'_>>(b).is_ok(),
        ),
        (
            "capture",
            r#"{"stored":1,"skipped":0,"evicted":7}"#.to_owned(),
            |b| serde_json::from_slice::<MemoryCaptureResponse>(b).is_ok(),
        ),
        (
            "mint",
            r#"{"token":"t","expires_at":"1970-01-01T00:00:00.001Z","future":1}"#.to_owned(),
            |b| serde_json::from_slice::<MintCredentialResponse<'_>>(b).is_ok(),
        ),
        (
            "usage_ack",
            r#"{"recorded_through":4,"future":1}"#.to_owned(),
            |b| serde_json::from_slice::<UsageAckResponse>(b).is_ok(),
        ),
        ("report", r#"{"ok":true,"future":1}"#.to_owned(), |b| {
            serde_json::from_slice::<ReportResponse>(b).is_ok()
        }),
        (
            "items",
            r#"{"stored_count":1,"skipped_count":0,"future":1}"#.to_owned(),
            |b| serde_json::from_slice::<ToolCallRecordsStored>(b).is_ok(),
        ),
    ]
}

/// What the runner WRITES stays closed: an unknown key is refused on sight,
/// before serde even notices the fields that are missing.
#[test]
fn test_runner_written_bodies_still_refuse_an_unknown_field() {
    let body = br#"{"future":1}"#;
    let refusals: [(&str, Refusal); 6] = [
        ("report", |b| {
            serde_json::from_slice::<ReportRequest<'_>>(b)
                .err()
                .map(|e| e.to_string())
        }),
        ("heartbeat", |b| {
            serde_json::from_slice::<HeartbeatRequest<'_>>(b)
                .err()
                .map(|e| e.to_string())
        }),
        ("activity", |b| {
            serde_json::from_slice::<ActivityRequest<'_>>(b)
                .err()
                .map(|e| e.to_string())
        }),
        ("memory push", |b| {
            serde_json::from_slice::<MemoryPushRequest<'_>>(b)
                .err()
                .map(|e| e.to_string())
        }),
        ("mint", |b| {
            serde_json::from_slice::<MintCredentialRequest<'_>>(b)
                .err()
                .map(|e| e.to_string())
        }),
        ("items", |b| {
            serde_json::from_slice::<ToolCallRecordsRequest<'_>>(b)
                .err()
                .map(|e| e.to_string())
        }),
    ];

    for (name, refusal) in &refusals {
        let reason = refusal(body);
        assert!(
            reason
                .as_deref()
                .is_some_and(|text| text.starts_with("unknown field `future`")),
            "{name}: {reason:?}"
        );
    }
}
