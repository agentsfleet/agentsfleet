//! The daemon's own record of each upload, never a read of the bucket, owns
//! publication.

use super::*;
use crate::recovery::{Capture, Restore, TestHttpsServer};
use af_wire::durable_task::CheckpointTransfer;
use base64::Engine as _;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

fn missing_registration(call: &Call, archive: &mut Archive) -> Answer {
    let Answer::Reply(bytes) = archive.respond(call) else {
        return Answer::Fail(crate::error::config("registration fixture refused"));
    };
    let mut page: CheckpointObjectsPage = serde_json::from_slice(&bytes).unwrap();
    for object in &mut page.items {
        object.status = CheckpointObjectStatus::Missing;
        object.nonce = Some(base64::prelude::BASE64_STANDARD.encode([4; af_crypto::NONCE_LEN]));
        object.data_key = Some(base64::prelude::BASE64_STANDARD.encode([7; af_crypto::KEY_LEN]));
        archive.objects.insert(
            object.object_id.clone(),
            serde_json::to_value(&object).unwrap(),
        );
    }
    json(&page)
}

#[tokio::test]
async fn already_received_ciphertext_is_committed_without_a_second_physical_upload()
-> crate::Result<()> {
    let (plane, mut calls, state) = remote(Archive::empty(), |call, archive| {
        (call.verb == Verb::DurableTaskCheckpointObjectsRegister)
            .then(|| missing_registration(call, archive))
    });
    let identity = id();
    let task = task();
    let saved = Capture {
        plane: &plane,
        transfers: &crate::recovery::Transfers::new()?,
        run: &identity,
        workspace: &identity,
        fence: FENCE,
        task: &task,
        taken: &taken(),
        mode: CheckpointMode::Incremental,
        base: None,
        stop: &CancellationToken::new(),
        lineage: None,
        slot: None,
        build_cache: None,
    }
    .run(None, Zeroizing::new(b"private history".to_vec()), vec![])
    .await?;
    assert!(saved.manifest_root.is_some());
    let requests = drain(&mut calls).await;
    assert_uploaded_once(&requests, &state);
    Ok(())
}

/// When a pin's `expires_at` is already clamped at `operation_deadline` inside
/// the final 90-second renewal margin, `Session::renew` skips redundant pin
/// renewal RPCs (`FS13`).
#[tokio::test]
async fn pin_already_at_operation_deadline_skips_redundant_renewal() -> crate::Result<()> {
    let mut archive = Archive::empty();
    let near_deadline = clock::after(clock::now(), Duration::from_secs(30));
    archive.plan.pin.operation_deadline = near_deadline;
    archive.plan.pin.expires_at = near_deadline;
    let (plane, mut calls, _state) = remote(archive, |call, archive| {
        (call.verb == Verb::DurableTaskCheckpointObjectsRegister)
            .then(|| missing_registration(call, archive))
    });
    let identity = id();
    let task = task();
    let saved = Capture {
        plane: &plane,
        transfers: &crate::recovery::Transfers::new()?,
        run: &identity,
        workspace: &identity,
        fence: FENCE,
        task: &task,
        taken: &taken(),
        mode: CheckpointMode::Incremental,
        base: None,
        stop: &CancellationToken::new(),
        lineage: None,
        slot: None,
        build_cache: None,
    }
    .run(None, Zeroizing::new(b"private history".to_vec()), vec![])
    .await?;
    assert!(saved.manifest_root.is_some());
    let requests = drain(&mut calls).await;
    assert_eq!(
        requests
            .iter()
            .filter(|call| call.verb == Verb::DurableTaskCheckpointPin)
            .count(),
        0,
        "a pin already at operation_deadline needs no renewal RPC"
    );
    Ok(())
}

/// A chunk the bucket takes is a PUT the commit reports, so the daemon keeps
/// the edge to the object only the bucket now holds.
#[tokio::test]
async fn a_chunk_the_bucket_accepts_is_reported_to_the_commit_as_uploaded()
-> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let bucket = TestHttpsServer::with_headers(
        http::StatusCode::OK,
        Vec::new(),
        false,
        http::HeaderMap::new(),
    )
    .await?;
    let link = bucket.endpoint().to_owned();
    let (plane, mut calls, state) = remote(Archive::empty(), move |call, archive| {
        match call.verb {
            Verb::DurableTaskCheckpointObjectsRegister => {
                return Some(missing_registration(call, archive));
            }
            Verb::DurableTaskCheckpointUploads => {}
            _ => return None,
        }
        let Answer::Reply(bytes) = archive.respond(call) else {
            return Some(Answer::Fail(crate::error::config("upload fixture refused")));
        };
        let mut page: CheckpointObjectsPage = serde_json::from_slice(&bytes).unwrap();
        for object in &mut page.items {
            object.status = CheckpointObjectStatus::Missing;
            object.transfer = Some(CheckpointTransfer {
                url: link.clone(),
                headers: BTreeMap::from([("if-none-match".to_owned(), "*".to_owned())]),
                expires_at: clock::after(clock::now(), Duration::from_secs(30)),
            });
        }
        Some(json(&page))
    });
    let identity = id();
    let task = task();
    let saved = Capture {
        plane: &plane,
        transfers: &bucket.transfers(),
        run: &identity,
        workspace: &identity,
        fence: FENCE,
        task: &task,
        taken: &taken(),
        mode: CheckpointMode::Incremental,
        base: None,
        stop: &CancellationToken::new(),
        lineage: None,
        slot: None,
        build_cache: None,
    }
    .run(None, Zeroizing::new(b"private history".to_vec()), vec![])
    .await?;

    assert!(saved.manifest_root.is_some());
    let requests = drain(&mut calls).await;
    let commit: CheckpointCommitInput = body(
        requests
            .iter()
            .find(|call| call.verb == Verb::DurableTaskCheckpointCommit)
            .unwrap(),
    );
    assert_eq!(commit.uploaded.len(), 1, "the one chunk the bucket took");
    assert!(state.lock().unwrap().plan.manifest_root.is_some());
    bucket.finish().await
}

#[tokio::test]
async fn upload_response_cannot_replace_registered_ciphertext() -> crate::Result<()> {
    for (fault, expected) in [
        ("missing", "checkpoint upload batch is incomplete"),
        ("identity", "checkpoint upload names another object"),
        ("repository", "checkpoint ciphertext authorization differs"),
        ("digest", "checkpoint ciphertext authorization differs"),
        ("length", "checkpoint ciphertext authorization differs"),
        ("transfer", "checkpoint upload transfer is absent"),
    ] {
        let (plane, mut calls, state) = remote(Archive::empty(), move |call, archive| {
            upload_reply(call, archive, fault)
        });
        let identity = id();
        let task = task();
        let error = Capture {
            plane: &plane,
            transfers: &crate::recovery::Transfers::new()?,
            run: &identity,
            workspace: &identity,
            fence: FENCE,
            task: &task,
            taken: &taken(),
            mode: CheckpointMode::Incremental,
            base: None,
            stop: &CancellationToken::new(),
            lineage: None,
            slot: None,
            build_cache: None,
        }
        .run(None, Zeroizing::new(b"private history".to_vec()), vec![])
        .await
        .unwrap_err();
        config_failure(&error, expected);
        assert!(state.lock().unwrap().plan.manifest_root.is_none());
        let requests = drain(&mut calls).await;
        assert!(
            !requests
                .iter()
                .any(|call| call.verb == Verb::DurableTaskCheckpointCommit)
        );
        assert_eq!(phases(&requests).last().map(String::as_str), Some("failed"));
    }
    Ok(())
}

fn upload_reply(call: &Call, archive: &mut Archive, fault: &str) -> Option<Answer> {
    if call.verb == Verb::DurableTaskCheckpointObjectsRegister {
        return Some(missing_registration(call, archive));
    }
    if call.verb == Verb::DurableTaskCheckpointUploads {
        let Answer::Reply(bytes) = archive.respond(call) else {
            return Some(Answer::Fail(crate::error::config("upload fixture refused")));
        };
        let mut page: CheckpointObjectsPage = serde_json::from_slice(&bytes).unwrap();
        if fault == "missing" {
            page.items.clear();
        }
        for object in &mut page.items {
            match fault {
                "identity" => object.object_id = PAGE.to_owned(),
                "repository" => object.repository = "other/repository".to_owned(),
                "digest" => object.ciphertext_sha256 = Some("f".repeat(64)),
                "length" => object.ciphertext_length = Some(17),
                "transfer" => object.status = CheckpointObjectStatus::Missing,
                _ => {}
            }
        }
        return Some(json(&page));
    }
    None
}

#[tokio::test]
async fn history_download_requires_exact_object_scope_length_and_read_authority()
-> crate::Result<()> {
    let different_objects = "checkpoint restore authorization differs from requested objects";
    for (fault, expected) in [
        ("missing", different_objects),
        ("repository", different_objects),
        ("length", "checkpoint ciphertext length is invalid"),
        ("authority", "checkpoint read authority is absent"),
    ] {
        let object_id = "019f0000-0000-7000-8000-000000000010";
        let mut archive = Archive::saved(vec![]);
        let page = archive.pages.get_mut(PAGE).unwrap();
        page.history_objects = vec![object_id.to_owned(), object_id.to_owned()];
        archive.plan.manifest_root = Some(root(PAGE, page));
        let (plane, mut calls, _) = remote(archive, move |call, archive| {
            history_reply(call, archive, fault, object_id)
        });
        let identity = id();
        let task = task();
        let error = Restore {
            plane: &plane,
            transfers: &crate::recovery::Transfers::new()?,
            run: &identity,
            workspace: &identity,
            fence: FENCE,
            task: &task,
            stop: &CancellationToken::new(),
        }
        .run(None)
        .await
        .unwrap_err();
        if fault == "length" {
            // The chunk store's own check refuses a length no sealed chunk has.
            let refusal = std::error::Error::source(&error).map(ToString::to_string);
            assert!(
                matches!(error.kind(), crate::error::ErrorKind::ChunkStore { .. })
                    && refusal.is_some_and(|refusal| refusal.contains(expected)),
                "{error}"
            );
        } else {
            config_failure(&error, expected);
        }
        let requests = drain(&mut calls).await;
        assert_eq!(
            requests
                .iter()
                .filter(|call| call.verb == Verb::DurableTaskCheckpointAuthorizations)
                .count(),
            2
        );
        assert_eq!(phases(&requests).last().map(String::as_str), Some("failed"));
    }
    Ok(())
}

fn assert_uploaded_once(requests: &[Call], state: &Arc<Mutex<Archive>>) {
    let upload: CheckpointUploadsInput = body(
        requests
            .iter()
            .find(|call| call.verb == Verb::DurableTaskCheckpointUploads)
            .unwrap(),
    );
    assert_eq!(upload.objects.len(), 1);
    assert_eq!(
        upload.objects.first().unwrap().ciphertext_length,
        af_chunk_store::stored_ceiling(15, af_wire::durable_task::CheckpointCipher::Aes256Gcm)
    );
    assert_eq!(upload.objects.first().unwrap().ciphertext_sha256.len(), 64);
    assert!(
        !requests
            .iter()
            .any(|call| call.verb == Verb::DurableTaskCheckpointAuthorizations),
        "nothing is read back"
    );
    let commit: CheckpointCommitInput = body(
        requests
            .iter()
            .find(|call| call.verb == Verb::DurableTaskCheckpointCommit)
            .unwrap(),
    );
    assert!(
        commit.uploaded.is_empty(),
        "an object the daemon already holds is not PUT, so not reported"
    );
    let object = state
        .lock()
        .unwrap()
        .objects
        .get(&upload.objects.first().unwrap().object_id)
        .cloned()
        .unwrap();
    assert_eq!(
        *object.get("transfer").unwrap(),
        serde_json::Value::Null,
        "verified reuse needs no physical URL"
    );
    assert_eq!(phases(requests).last().map(String::as_str), Some("saved"));
}

fn history_reply(call: &Call, archive: &Archive, fault: &str, object_id: &str) -> Option<Answer> {
    if call.verb != Verb::DurableTaskCheckpointAuthorizations {
        return None;
    }
    let input: CheckpointAuthorizationInput = body(call);
    if input.object_ids.is_empty() {
        return None;
    }
    assert_eq!(
        input.object_ids,
        [object_id],
        "repeated manifest chunks share one authorization"
    );
    let objects = if fault == "missing" {
        vec![]
    } else {
        vec![CheckpointObject {
            object_id: object_id.to_owned(),
            repository: if fault == "repository" {
                "other/repository".to_owned()
            } else {
                archive.plan.repository.clone()
            },
            plaintext: af_wire::durable_task::CheckpointPlaintext {
                sha256: "a".repeat(64),
                size: 1,
                kind: "history".to_owned(),
            },
            status: CheckpointObjectStatus::Reused,
            cipher: af_wire::durable_task::CheckpointCipher::default(),
            nonce: None,
            data_key: None,
            ciphertext_sha256: Some("b".repeat(64)),
            // One byte sealed and its form's byte is the shortest object.
            ciphertext_length: if fault == "length" {
                Some(17)
            } else {
                Some(18)
            },
            transfer: None,
        }]
    };
    Some(json(&CheckpointAuthorizations {
        plan: archive.plan.clone(),
        objects,
    }))
}
