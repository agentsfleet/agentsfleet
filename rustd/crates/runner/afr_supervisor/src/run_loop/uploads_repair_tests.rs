//! Verify disk contents, including files reused across turns.
use bytes::Bytes;
use std::sync::atomic::Ordering;

use super::{
    FakeGuest, Server, StatusCode, UploadPlacement, bare_payload, descriptor, history_turn,
    prepare_run_uploads,
};

#[tokio::test]
async fn a_corrupted_same_size_file_on_disk_is_overwritten_with_verified_bytes() {
    for historical in [false, true] {
        repair_attachment(historical).await;
    }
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

async fn repair_attachment(historical: bool) {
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
    if historical {
        payload
            .history
            .push(history_turn(std::mem::take(&mut payload.uploads)));
    }
    let prepared = prepare_run_uploads("r1", &srv.transfers, &payload, Some(&guest)).await;
    srv.finish().await.unwrap();
    assert_eq!(prepared[0].placement, UploadPlacement::Placed);
    assert_eq!(
        prepared[0].verified_bytes.as_deref(),
        (!historical).then_some(good.as_slice())
    );
    assert_eq!(guest.writes.load(Ordering::SeqCst), 1);

    assert_eq!(
        guest.files.lock().unwrap()[".agentsfleet/uploads/u-fix/doc.txt"].as_ref(),
        good
    );
}
