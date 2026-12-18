//! Unit tests for run-upload link lifetimes and lookup/signing degradation paths.
#![expect(
    clippy::expect_used,
    reason = "test module constructs deterministic ids and storage configs"
)]

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_core::test_util::trace::Capture;
use af_crypto::{entropy::Entropy, secret::Kek};
use af_wire::run::{RunUpload, Turn};
use af_wire::turn::TurnKind;

use super::{
    EVENT_UPLOAD_LOOKUP_FAILED, EVENT_UPLOAD_SIGN_FAILED, link_lifetime, resolve_run_uploads,
    sign_uploads,
};
use crate::durable_task::storage::{CheckpointKeys, CheckpointStorageConfig, R2CheckpointStore};
use crate::upload::StoredUpload;

fn sample_id(n: u16) -> Uuid7 {
    Uuid7::parse(&format!("019f0000-0000-7000-8000-{n:012x}")).expect("uuid")
}

fn history_stub(up: &Uuid7) -> Turn<'static> {
    Turn {
        sequence: 1,
        actor: Cow::Borrowed("steer:u"),
        event_type: Some(TurnKind::Chat),
        message: Cow::Borrowed("hi"),
        uploads: vec![RunUpload {
            id: up.as_str().to_owned(),
            name: None,
            media_type: String::new(),
            size_bytes: 0,
            sha256: String::new(),
            url: None,
        }],
        calls: Vec::new(),
        answer: Cow::Borrowed("ok"),
        task: None,
    }
}

fn unreachable_store(db: afd_db::Db, ws: &Uuid7) -> R2CheckpointStore {
    let kek = Arc::new(Kek::from_bytes([0x55; 32]));
    let keys = CheckpointKeys::new(
        db.clone(),
        afd_vault::Vault::new(db, kek, Entropy::new()),
        af_wire::durable_task::CheckpointCipher::default(),
    );
    let cfg = garde::Unvalidated::new(CheckpointStorageConfig {
        endpoint: "https://example.invalid".to_owned(),
        bucket: "test-bucket".to_owned(),
        credential_name: "r2".to_owned(),
    })
    .validate()
    .expect("cfg");
    let client = afd_identity::direct::direct(Duration::from_secs(1))
        .build()
        .expect("http");
    R2CheckpointStore::new(cfg, ws.clone(), keys, client)
}

#[test]
fn an_upload_link_is_still_valid_after_a_restore_that_used_its_whole_budget() {
    assert_eq!(
        link_lifetime(Duration::from_mins(15)),
        Duration::from_mins(75)
    );
    assert_eq!(
        link_lifetime(Duration::from_mins(90)),
        Duration::from_mins(150)
    );
}

#[tokio::test]
async fn upload_lookup_errors_clear_history_stubs_and_return_empty() {
    let log = Capture::install();
    let db = afd_db::test_util::unreachable_db();
    let (ws, fleet, up) = (sample_id(1), sample_id(2), sample_id(3));
    let mut history = vec![history_stub(&up)];
    let req = format!(r#"{{"message":"x","uploads":["{}"]}}"#, up.as_str());
    let chat = resolve_run_uploads(
        &db,
        None,
        &ws,
        &fleet,
        &req,
        TurnKind::Chat,
        false,
        &mut history,
        Duration::from_secs(60),
    )
    .await;
    assert_eq!(chat, Vec::new());
    assert_eq!(history.first().expect("history turn").uploads, Vec::new());

    let cont = resolve_run_uploads(
        &db,
        None,
        &ws,
        &fleet,
        "{}",
        TurnKind::Continuation,
        true,
        &mut [],
        Duration::from_secs(60),
    )
    .await;
    assert_eq!(cont, Vec::new());
    let events: Vec<_> = log
        .events()
        .into_iter()
        .filter(|e| e.field("event") == Some(EVENT_UPLOAD_LOOKUP_FAILED))
        .collect();
    assert_eq!(events.len(), 2);
    assert!(events.iter().all(|e| {
        e.field("fleet_id") == Some(fleet.as_str()) && e.field("error_code").is_some()
    }));
}

#[tokio::test]
async fn signing_without_storage_or_with_unreachable_vault_omits_urls() {
    let log = Capture::install();
    let db = afd_db::test_util::unreachable_db();
    let (ws, fleet, up) = (sample_id(1), sample_id(2), sample_id(3));
    let row = StoredUpload {
        id: up.clone(),
        name: Some("a.pdf".to_owned()),
        media_type: "application/pdf".to_owned(),
        size_bytes: 4,
        sha256: "a".repeat(64),
    };
    let unsigned = sign_uploads(
        None,
        &ws,
        &fleet,
        vec![row.clone()],
        Duration::from_secs(60),
    )
    .await;
    assert!(unsigned.get(up.as_str()).is_some_and(|u| u.url.is_none()));

    let store = unreachable_store(db, &ws);
    let failed = sign_uploads(
        Some(&store),
        &ws,
        &fleet,
        vec![row],
        Duration::from_secs(60),
    )
    .await;
    assert!(failed.get(up.as_str()).is_some_and(|u| u.url.is_none()));
    let events: Vec<_> = log
        .events()
        .into_iter()
        .filter(|e| e.field("event") == Some(EVENT_UPLOAD_SIGN_FAILED))
        .collect();
    assert_eq!(events.len(), 1);
    let event = events.first().expect("sign failure event");
    assert_eq!(event.field("fleet_id"), Some(fleet.as_str()));
    assert!(event.field("error_code").is_some());
}
