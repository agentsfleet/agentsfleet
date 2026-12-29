//! Bounds and billing acknowledgements are identical on either carrier.

use af_wire::protocol::{Down, StreamKind, Up};
use garde::Validate as _;
use serde::de::Error as _;
use serde_json::json;

const RUN: &str = "019a3c00-0000-7000-8000-000000000001";

fn required<T>(value: Option<T>) -> serde_json::Result<T> {
    value.ok_or_else(|| serde_json::Error::custom("expected protocol test value"))
}

#[test]
fn a_heartbeat_names_every_run_a_host_holds() -> serde_json::Result<()> {
    let host_facts = json!({
        "capability_report": null,
        "selftest": null,
        "parked": [],
        "closing": false,
        "host": { "cpu_count": null, "memory_bytes": null, "free_disk_bytes": null }
    });
    for count in [0, 65, 1_000] {
        let body = json!({
            "type": "heartbeat",
            "request_id": 1,
            "connection_id": RUN,
            "host_facts": host_facts,
            "active_attempts": vec![RUN; count],
            "parked": [],
            "closing": false
        });
        let encoded = body.to_string();
        assert!(encoded.len() < StreamKind::Control.message_bytes_max());
        let decoded: Up<'_> = serde_json::from_str(&encoded)?;
        decoded.validate().map_err(serde_json::Error::custom)?;
    }
    Ok(())
}

#[test]
fn a_hello_names_every_run_and_every_idle_worker() -> serde_json::Result<()> {
    for (running, credits) in [(65, 0), (0, 65)] {
        let body = json!({
            "type": "hello", "request_id": 1,
            "running": vec![RUN; running], "credits": credits,
        });
        let encoded = body.to_string();
        let decoded: Up<'_> = serde_json::from_str(&encoded)?;
        decoded.validate().map_err(serde_json::Error::custom)?;
    }
    Ok(())
}

#[test]
fn message_kinds_select_their_stream_and_pending_answer() -> serde_json::Result<()> {
    let ping: Up<'_> = serde_json::from_str(r#"{"type":"ping","request_id":7}"#)?;
    assert_eq!(ping.stream_kind(), StreamKind::Control);
    assert_eq!(ping.request_id().map(std::num::NonZeroU64::get), Some(7));
    let ready: Up<'_> = serde_json::from_str(
        r#"{"type":"ready","credits":1,"revision":1,"observed_assignments":0}"#,
    )?;
    assert_eq!(ready.request_id(), None);
    let cancel: Down<'_> = serde_json::from_str(
        r#"{"type":"cancel","run_id":"019a3c00-0000-7000-8000-000000000001","error_code":"UZ-RUN-022"}"#,
    )?;
    assert_eq!(cancel.stream_kind(), StreamKind::Control);
    assert_eq!(cancel.request_id(), None);
    let ready: Down<'_> = serde_json::from_str(r#"{"type":"base_ready"}"#)?;
    assert_eq!(ready.stream_kind(), StreamKind::Control);
    assert_eq!(ready.request_id(), None);
    assert_eq!(serde_json::to_string(&ready)?, r#"{"type":"base_ready"}"#);
    Ok(())
}

#[test]
fn the_context_verb_rides_the_work_stream_and_answers_its_request() -> serde_json::Result<()> {
    let load_text = json!({"type": "context_load", "request_id": 3,
        "run_id": RUN, "request": {"fencing_token": 2}})
    .to_string();
    let load: Up<'_> = serde_json::from_str(&load_text)?;
    let save_text = json!({"type": "context_save", "request_id": 4,
        "run_id": RUN, "request": {"fencing_token": 2, "resource_version": 1,
            "checkpoint": {"generation": 2}}})
    .to_string();
    let save: Up<'_> = serde_json::from_str(&save_text)?;
    for (up, id) in [(&load, 3), (&save, 4)] {
        up.validate().map_err(serde_json::Error::custom)?;
        assert_eq!(up.stream_kind(), StreamKind::Work);
        assert_eq!(up.request_id().map(std::num::NonZeroU64::get), Some(id));
    }
    let loaded_text = json!({"type": "context_loaded",
        "request_id": 3, "run_id": RUN, "answer": {"status": "ok", "response": {
            "scope": "draft:x", "resource_version": 0}}})
    .to_string();
    let loaded: Down<'_> = serde_json::from_str(&loaded_text)?;
    assert_eq!(loaded.stream_kind(), StreamKind::Work);
    assert_eq!(loaded.request_id().map(std::num::NonZeroU64::get), Some(3));
    Ok(())
}

#[test]
fn a_context_fence_no_thread_can_hold_is_refused() -> serde_json::Result<()> {
    let past = u64::MAX;
    let load_text = json!({"type": "context_load", "request_id": 1,
        "run_id": RUN, "request": {"fencing_token": past}})
    .to_string();
    let load: Up<'_> = serde_json::from_str(&load_text)?;
    let report = required(load.validate().err())?;
    assert!(report.to_string().contains("fencing_token"), "{report}");
    Ok(())
}

#[test]
fn a_context_save_never_prints_its_checkpoint() {
    let save = af_wire::context::ContextSaveRequest {
        fencing_token: 2,
        resource_version: 1,
        checkpoint: json!({"summary": {"goal": "a private goal"}}),
    };
    let printed = format!("{save:?}");
    assert!(!printed.contains("a private goal"), "{printed}");
    assert!(printed.contains("resource_version"), "{printed}");
}

#[test]
fn a_welcome_carries_the_daemons_frame_ceilings_or_implies_todays() -> serde_json::Result<()> {
    let sized = r#"{"type":"welcome","request_id":1,"connection_id":"c","heartbeat_interval_ms":15000,"heartbeat_expires_at":"2026-11-08T10:00:45.000Z","max_message_bytes":1048576,"max_control_message_bytes":65536}"#;
    let Down::Welcome {
        max_message_bytes,
        max_control_message_bytes,
        ..
    } = serde_json::from_str::<Down<'_>>(sized)?
    else {
        return Err(serde_json::Error::custom("expected a welcome"));
    };
    assert_eq!(
        (max_message_bytes, max_control_message_bytes),
        (1_048_576, 65_536)
    );
    let older = r#"{"type":"welcome","request_id":1,"connection_id":"c","heartbeat_interval_ms":15000,"heartbeat_expires_at":"2026-11-08T10:00:45.000Z"}"#;
    let Down::Welcome {
        max_message_bytes,
        max_control_message_bytes,
        ..
    } = serde_json::from_str::<Down<'_>>(older)?
    else {
        return Err(serde_json::Error::custom("expected a welcome"));
    };
    assert_eq!(
        (
            max_message_bytes as usize,
            max_control_message_bytes as usize
        ),
        (
            af_wire::protocol::MESSAGE_BYTES_MAX,
            af_wire::protocol::CONTROL_MESSAGE_BYTES_MAX
        )
    );
    Ok(())
}
