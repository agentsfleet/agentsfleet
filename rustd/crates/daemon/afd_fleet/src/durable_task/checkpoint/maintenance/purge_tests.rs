//! Unit tests for `purge::delete` and `purge::acknowledge_all` deferral paths.
#![expect(
    clippy::expect_used,
    reason = "test module: unmet fixture preconditions fail loudly"
)]

use std::collections::BTreeMap;
use std::sync::Arc;

use af_core::{id::Uuid7, test_util::trace::Capture};
use af_crypto::{entropy::Entropy, secret::Kek};
use afd_turns::Turns;
use object_store::aws::AmazonS3Builder;

use super::{Purge, acknowledge_all, delete};
use crate::durable_task::{
    DurableTaskDependencies, DurableTasks,
    storage::{
        CheckpointKeys, CheckpointStorageConfig, DELETE_OBJECTS_KEYS, R2CheckpointStore,
        StorageSession,
    },
};
use crate::run::test_dead;

fn sample_id(n: u16) -> Uuid7 {
    Uuid7::parse(&format!("019f0000-0000-7000-8000-{n:012x}")).expect("uuid")
}

fn unreachable_store() -> (afd_db::Db, R2CheckpointStore) {
    let db = afd_db::test_util::unreachable_db();
    let kek = Arc::new(Kek::from_bytes([0x66; 32]));
    let keys = CheckpointKeys::new(
        db.clone(),
        afd_vault::Vault::new(db.clone(), kek, Entropy::new()),
        af_wire::durable_task::CheckpointCipher::default(),
    );
    let config = garde::Unvalidated::new(CheckpointStorageConfig {
        endpoint: "https://example.invalid".to_owned(),
        bucket: "test-bucket".to_owned(),
        credential_name: "r2".to_owned(),
    })
    .validate()
    .expect("config");
    let client = afd_identity::direct::direct(std::time::Duration::from_secs(1))
        .build()
        .expect("http client");
    let store = R2CheckpointStore::new(config, sample_id(1), keys, client);
    (db, store)
}

fn unreachable_session(store: &R2CheckpointStore) -> StorageSession<'_> {
    let backend = AmazonS3Builder::new()
        .with_bucket_name("test-bucket")
        .with_endpoint("http://127.0.0.1:1")
        .with_region("auto")
        .with_access_key_id("ak")
        .with_secret_access_key("sk")
        .with_allow_http(true)
        .with_virtual_hosted_style_request(false)
        .build()
        .expect("s3 client");
    StorageSession::for_test(store, backend)
}

#[tokio::test]
async fn delete_defers_on_empty_and_oversized_batches() {
    let _capture = Capture::install();
    let (_db, store) = unreachable_store();
    let session = unreachable_session(&store);

    let mut deferred = 0;
    let empty = delete(&session, Vec::new(), &mut deferred).await;
    assert!(empty.is_empty());
    assert_eq!(deferred, 0);

    let stamp = jiff_sqlx::Timestamp::from(af_core::clock::now());
    let oversized: Vec<Purge> = (0..=DELETE_OBJECTS_KEYS)
        .map(|idx| Purge {
            object_id: sample_id(u16::try_from(idx + 10).unwrap_or(u16::MAX)),
            workspace_id: sample_id(2),
            bucket_reference: store.bucket_reference().to_owned(),
            multipart_id: None,
            updated_at: stamp,
        })
        .collect();
    let failed = delete(&session, oversized, &mut deferred).await;
    assert!(failed.is_empty());
    assert_eq!(
        deferred,
        u64::try_from(DELETE_OBJECTS_KEYS + 1).unwrap_or(0)
    );
}

#[tokio::test]
async fn acknowledge_all_defers_when_database_is_unreachable() {
    let _capture = Capture::install();
    let (db, _store) = unreachable_store();
    let stamp = jiff_sqlx::Timestamp::from(af_core::clock::now());
    let plane = test_dead::plane();
    let turns = Turns::new(db, plane.runs.streams(), Entropy::new());
    let tasks = DurableTasks::new(
        plane.runs.clone(),
        turns,
        DurableTaskDependencies::from(&plane),
    );
    let mut ack_deferred = 0;
    let completed = acknowledge_all(
        &tasks,
        BTreeMap::from([(
            sample_id(2),
            vec![(sample_id(3), stamp), (sample_id(4), stamp)],
        )]),
        &mut ack_deferred,
    )
    .await;
    assert_eq!(completed, 0);
    assert_eq!(ack_deferred, 2);
}
