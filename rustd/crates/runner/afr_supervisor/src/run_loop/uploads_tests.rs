#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use af_guest_wire::error::{Result as GuestResult, file_calls_unsupported};
use af_guest_wire::{DirEntry, EntryKind, FileContent, Listing};
use af_wire::run::{RunPayload, RunUpload, Turn};
use af_wire::turn::TurnKind;
use afr_agent::UploadPlacement;
use afr_guest_client::{GuestAgent, Process, ProcessId, Spawn};
use axum::http::StatusCode;
use bytes::Bytes;

use super::{has_uploads, prepare_run_uploads};
use crate::recovery::{TransferTestServer as Server, Transfers};

#[derive(Debug, Default)]
struct FakeGuest {
    files: Mutex<BTreeMap<String, Bytes>>,
    reads: AtomicUsize,
    writes: AtomicUsize,
    fail_writes: bool,
    reported_size: Option<u64>,
}

impl FakeGuest {
    fn with_file(path: &str, bytes: &[u8]) -> Self {
        let mut files = BTreeMap::new();
        files.insert(path.to_owned(), Bytes::copy_from_slice(bytes));
        Self {
            files: Mutex::new(files),
            ..Self::default()
        }
    }

    fn failing_writes() -> Self {
        Self {
            fail_writes: true,
            ..Self::default()
        }
    }
}

#[async_trait::async_trait]
impl GuestAgent for FakeGuest {
    async fn spawn(&self, _: &Spawn) -> GuestResult<Process> {
        Err(file_calls_unsupported())
    }
    async fn write(&self, _: ProcessId, _: Bytes) -> GuestResult<()> {
        Err(file_calls_unsupported())
    }
    async fn kill(&self, _: ProcessId) -> GuestResult<()> {
        Err(file_calls_unsupported())
    }

    async fn list_dir(&self, path: &str) -> GuestResult<Listing> {
        let prefix = format!("{path}/");
        let entries = self
            .files
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(k, v)| {
                let name = k.strip_prefix(&prefix)?;
                (!name.contains('/')).then(|| DirEntry {
                    name: name.to_owned(),
                    kind: EntryKind::File,
                    size: self.reported_size.unwrap_or(v.len() as u64),
                })
            })
            .collect();
        Ok(Listing {
            entries,
            truncated: false,
        })
    }

    async fn read_file(&self, path: &str, _: u64) -> GuestResult<FileContent> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        let data = self
            .files
            .lock()
            .unwrap()
            .get(path)
            .cloned()
            .ok_or_else(file_calls_unsupported)?;
        Ok(FileContent {
            data,
            truncated: false,
        })
    }

    async fn write_file(&self, path: &str, data: Bytes) -> GuestResult<()> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        if self.fail_writes {
            return Err(file_calls_unsupported());
        }
        self.files.lock().unwrap().insert(path.to_owned(), data);
        Ok(())
    }
}

fn bare_payload() -> RunPayload<'static> {
    let raw = r#"{"run_id":"r1","fencing_token":1,"run_expires_at":"1970-01-01T00:00:00.000Z",
        "event":{"turn_id":"t1","fleet_id":"f1","workspace_id":"w1","actor":"steer:u",
        "event_type":"chat","request_json":"{\"message\":\"hi\"}","created_at":"1970-01-01T00:00:00.000Z"},
        "policy":{"network_policy":{},"tools":[],"secrets_map":null,"mintable":[],"provider":"p",
        "api_key":"k","inference_host":"h","base_url":null,"repository_binding":null,
        "context":{"tool_window":1,"memory_checkpoint_every":1,"stage_chunk_threshold":0.5,"model":"m","context_cap_tokens":0}},
        "name":"fleet","history":[],"resume_park":false,"resume_from_checkpoint":false,"inputs_waiting":false,
        "owner":{"kind":"fleet","fleet_id":"f1"}}"#;
    serde_json::from_str(raw).unwrap()
}

fn descriptor(id: &str, name: Option<&str>, bytes: &[u8], url: Option<String>) -> RunUpload {
    RunUpload {
        id: id.to_owned(),
        name: name.map(str::to_owned),
        media_type: "image/png".to_owned(),
        size_bytes: bytes.len() as u64,
        sha256: af_core::etag::sha256_hex(bytes),
        url,
    }
}

fn unplaced(reason: &str) -> UploadPlacement {
    UploadPlacement::Unplaced {
        reason: reason.to_owned(),
    }
}

fn history_turn(uploads: Vec<RunUpload>) -> Turn<'static> {
    Turn {
        sequence: 1,
        actor: Cow::Borrowed("steer:u"),
        event_type: Some(TurnKind::Chat),
        message: Cow::Borrowed("hi"),
        uploads,
        calls: Vec::new(),
        answer: Cow::Borrowed("ok"),
        task: None,
    }
}

#[tokio::test]
async fn a_file_already_in_the_sandbox_is_not_fetched_again() {
    let data = b"already-present-bytes";
    let guest = FakeGuest::with_file(".agentsfleet/uploads/u-present/shot.png", data);
    let mut payload = bare_payload();
    assert!(!has_uploads(&payload));
    payload.history.push(history_turn(vec![descriptor(
        "u-present",
        Some("shot.png"),
        data,
        Some("https://127.0.0.1:1/never-fetched".to_owned()),
    )]));
    assert!(has_uploads(&payload));

    let transfers = Transfers::new().unwrap();
    let prepared = prepare_run_uploads("r1", &transfers, &payload, Some(&guest)).await;
    assert_eq!(prepared.len(), 1);
    assert_eq!(prepared[0].placement, UploadPlacement::Placed);
    assert_eq!(prepared[0].verified_bytes, None);
    assert_eq!(guest.writes.load(Ordering::SeqCst), 0);

    payload.uploads = vec![descriptor(
        "u-present",
        Some("shot.png"),
        data,
        Some("https://127.0.0.1:1/never-fetched".to_owned()),
    )];
    let prepared = prepare_run_uploads("r1", &transfers, &payload, Some(&guest)).await;
    assert_eq!(prepared[0].placement, UploadPlacement::Placed);
    assert_eq!(prepared[0].verified_bytes.as_deref(), Some(data.as_slice()));
    assert_eq!(guest.writes.load(Ordering::SeqCst), 0);

    let mut big_guest = FakeGuest::with_file(".agentsfleet/uploads/u-big/big.bin", b"x");
    big_guest.reported_size = Some(af_guest_wire::MAX_READ_BYTES + 1);
    let mut big_desc = descriptor("u-big", Some("big.bin"), b"x", None);
    big_desc.size_bytes = af_guest_wire::MAX_READ_BYTES + 1;
    let mut big_payload = bare_payload();
    big_payload.uploads = vec![big_desc];
    let big = prepare_run_uploads("r1", &transfers, &big_payload, Some(&big_guest)).await;
    assert_eq!(big[0].placement, unplaced("download link unavailable"));
    assert_eq!(big[0].verified_bytes, None);
    assert_eq!(big_guest.reads.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_fetched_file_that_fails_its_digest_is_neither_placed_nor_sent() {
    let original = b"authentic-bytes";
    let tampered = b"authentic-byteX";
    let srv = Server::start(StatusCode::OK, tampered.to_vec(), false)
        .await
        .unwrap();
    let guest = FakeGuest::default();
    let mut payload = bare_payload();
    payload.uploads = vec![descriptor(
        "u-tampered",
        Some("secret.png"),
        original,
        Some(srv.url.clone()),
    )];

    let prepared = prepare_run_uploads("r1", &srv.transfers, &payload, Some(&guest)).await;
    srv.finish().await.unwrap();
    assert_eq!(prepared.len(), 1);
    assert_eq!(prepared[0].placement, unplaced("digest mismatch"));
    assert_eq!(prepared[0].verified_bytes, None);
    assert_eq!(guest.writes.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_file_the_sandbox_cannot_hold_retains_verified_current_bytes() {
    let data = b"verified-png-bytes";
    let srv = Server::start(StatusCode::OK, data.to_vec(), false)
        .await
        .unwrap();
    let guest = FakeGuest::failing_writes();
    let mut payload = bare_payload();
    payload.uploads = vec![descriptor(
        "u-cur",
        Some("shot.png"),
        data,
        Some(srv.url.clone()),
    )];
    let prepared = prepare_run_uploads("r1", &srv.transfers, &payload, Some(&guest)).await;
    srv.finish().await.unwrap();
    assert_eq!(prepared[0].placement, unplaced("sandbox write failed"));
    assert_eq!(prepared[0].verified_bytes.as_deref(), Some(data.as_slice()));
}

#[tokio::test]
async fn api_only_runs_keep_current_bytes_and_skip_historical_downloads() {
    let data = b"verified-png-bytes";
    let srv = Server::start(StatusCode::OK, data.to_vec(), false)
        .await
        .unwrap();
    let mut payload = bare_payload();
    payload.uploads = vec![
        descriptor("u-nosb", Some("a.png"), data, Some(srv.url.clone())),
        descriptor("u-nosb", Some("a.png"), data, Some(srv.url.clone())),
        descriptor("u-nolink", Some("b.png"), data, None),
        descriptor(
            "u-badurl",
            Some("c.png"),
            data,
            Some("https://127.0.0.1:1/fail".to_owned()),
        ),
    ];
    payload.history.push(history_turn(vec![descriptor(
        "u-hist",
        Some("old.pdf"),
        data,
        Some("https://127.0.0.1:1/never-fetched".to_owned()),
    )]));
    let prepared = prepare_run_uploads("r1", &srv.transfers, &payload, None).await;
    srv.finish().await.unwrap();
    assert_eq!(prepared.len(), 4);
    assert_eq!(prepared[0].verified_bytes.as_deref(), Some(data.as_slice()));
    assert_eq!(prepared[1].placement, unplaced("download link unavailable"));
    assert_eq!(prepared[2].placement, unplaced("download failed"));
    assert_eq!(prepared[3].placement, unplaced("sandbox unavailable"));
    assert_eq!(prepared[3].verified_bytes, None);
}

#[tokio::test]
async fn a_continuation_places_earlier_uploads_without_retaining_model_bytes() {
    let data = b"continuation-file";
    let srv = Server::start(StatusCode::OK, data.to_vec(), false)
        .await
        .unwrap();
    let guest = FakeGuest::default();
    let mut payload = bare_payload();
    payload.event.event_type = TurnKind::Continuation;
    payload.uploads = vec![descriptor(
        "u-cont",
        Some("notes.txt"),
        data,
        Some(srv.url.clone()),
    )];
    let prepared = prepare_run_uploads("r1", &srv.transfers, &payload, Some(&guest)).await;
    srv.finish().await.unwrap();
    assert_eq!(prepared[0].placement, UploadPlacement::Placed);
    assert_eq!(prepared[0].verified_bytes, None);
    let stored = guest.files.lock().unwrap();
    let got = stored
        .get(".agentsfleet/uploads/u-cont/notes.txt")
        .map(Bytes::as_ref);
    assert_eq!(got, Some(data.as_slice()));
}

#[tokio::test]
async fn a_corrupted_same_size_file_on_disk_is_overwritten_with_verified_bytes() {
    let good = b"verified-payload";
    let bad = b"corruptedpayload";
    assert_eq!(good.len(), bad.len());
    let srv = Server::start(StatusCode::OK, good.to_vec(), false)
        .await
        .unwrap();
    let guest = FakeGuest::with_file(".agentsfleet/uploads/u-fix/doc.txt", bad);
    let mut payload = bare_payload();
    payload.uploads = vec![descriptor(
        "u-fix",
        Some("doc.txt"),
        good,
        Some(srv.url.clone()),
    )];
    let prepared = prepare_run_uploads("r1", &srv.transfers, &payload, Some(&guest)).await;
    srv.finish().await.unwrap();
    assert_eq!(prepared[0].placement, UploadPlacement::Placed);
    assert_eq!(prepared[0].verified_bytes.as_deref(), Some(good.as_slice()));
    assert_eq!(guest.writes.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_valid_download_is_verified_and_placed_under_uploads_dir() {
    let data = b"fresh-upload";
    let srv = Server::start(StatusCode::OK, data.to_vec(), false)
        .await
        .unwrap();
    let guest = FakeGuest::default();
    let mut payload = bare_payload();
    payload.uploads = vec![descriptor(
        "u-fresh",
        Some("../tricky/name.pdf"),
        data,
        Some(srv.url.clone()),
    )];
    let prepared = prepare_run_uploads("r1", &srv.transfers, &payload, Some(&guest)).await;
    srv.finish().await.unwrap();

    assert_eq!(prepared[0].placement, UploadPlacement::Placed);
    assert_eq!(prepared[0].verified_bytes.as_deref(), Some(data.as_slice()));
    let stored = guest.files.lock().unwrap();
    let got = stored
        .get(".agentsfleet/uploads/u-fresh/.._tricky_name.pdf")
        .map(Bytes::as_ref);
    assert_eq!(got, Some(data.as_slice()));
}
