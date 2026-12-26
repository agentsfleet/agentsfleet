//! Any HTTPS S3 origin is configurable; Tigris proves its bucket as R2 does,
//! and batched purges clear only the keys the bucket confirmed deleted.

use af_core::{error_code, etag::sha256_hex, id::Uuid7};
use afd_db::test_util::mint_id;
use afd_fleet::durable_task::{
    CheckpointMaintenanceCursor, DurableTaskLifecycle as _, storage::CheckpointStorageConfig,
};
use garde::Validate as _;
use std::collections::BTreeSet;

use super::{
    super::fixture::{Case, exercise},
    checkpoint_remote::{configured_at, store_at},
    checkpoint_server::{HOST, Server, TIGRIS_HOST},
    fixture::Decisions,
};

/// Due purges seeded for one sweep: a full S3 `DeleteObjects` request's worth.
const SEEDED: usize = 1_000;
/// How many of them the bucket lists under `<Errors>`.
const REFUSED: usize = 3;
/// The bucket every fixture configures.
const BUCKET: &str = "checkpoint-test";

// Value: protects=checkpoint storage is an HTTPS origin named by host, a Tigris bucket
// is proved before use, and a partial bulk delete never clears a row whose key
// survived; fails_when=the endpoint rule admits a literal address, credential, path or
// plain HTTP, Tigris is refused, purge falls back to one request per key, or a key
// listed under <Errors> loses its row; why_new=the endpoint was an R2-only pattern and
// purge sent one DeleteObjects per key; seam=garde validation of the production config type, the production maintenance
// pass over live Postgres, and real SDK requests to the private HTTPS fixture.
#[tokio::test]
async fn test_integration_tigris_allowlist_and_batch_gc_partial_errors() {
    allowlist();
    exercise(tigris).await;
}

/// The endpoint is any HTTPS origin named by host: R2, Tigris or another S3
/// service, never a literal address, a credential, a path or plain HTTP.
fn allowlist() {
    for endpoint in [
        format!("https://{HOST}"),
        "https://fly.storage.tigris.dev".to_owned(),
        "https://t3.storage.dev/".to_owned(),
        "https://s3.storage.example:9000".to_owned(),
    ] {
        assert!(
            config(&endpoint).validate().is_ok(),
            "{endpoint} is admitted"
        );
    }
    for endpoint in [
        "https://169.254.169.254/",
        "http://t3.storage.dev",
        "https://t3.storage.dev/checkpoint-test",
        "https://user@t3.storage.dev",
        "https://t3.storage.dev/?x-id=1",
    ] {
        assert!(
            config(endpoint).validate().is_err(),
            "{endpoint} is refused"
        );
    }
}

fn config(endpoint: &str) -> CheckpointStorageConfig {
    CheckpointStorageConfig {
        endpoint: endpoint.to_owned(),
        bucket: BUCKET.into(),
        credential_name: "checkpoint-test".into(),
    }
}

async fn tigris(case: &Case) {
    let fixture = Decisions::create(case).await;
    let server = Server::start_at(TIGRIS_HOST).await;
    let tasks = configured_at(&fixture, &server, TIGRIS_HOST).await;
    store_at(&fixture, &server, TIGRIS_HOST)
        .verify_bucket()
        .await
        .expect("a Tigris bucket honouring both bounds is usable");
    let careless = Server::ignoring_checksum_at(TIGRIS_HOST).await;
    let refused = store_at(&fixture, &careless, TIGRIS_HOST)
        .verify_bucket()
        .await
        .expect_err("a Tigris bucket that ignores the checksum stays unavailable");
    assert_eq!(refused.code(), error_code::DURABLE_TASK_STORAGE_UNAVAILABLE);
    careless.finish().await;

    let workspace = &case.scope.workspace_id;
    let objects: Vec<Uuid7> = (0..SEEDED).map(|_| mint_id()).collect();
    seed(case, &server, workspace, &objects).await;
    let refused: BTreeSet<Uuid7> = objects.iter().take(REFUSED).cloned().collect();
    for object in &refused {
        server.refuse_delete(key(workspace, object));
    }
    let requests_before = server.count("POST", &format!("/{BUCKET}"));

    let (mut purged, mut deferred, mut passes) = (0, 0, 0);
    loop {
        let pass = tasks
            .maintain_checkpoints(&mut CheckpointMaintenanceCursor::default())
            .await
            .expect("one maintenance pass");
        if (pass.purged, pass.deferred) == (0, 0) {
            break;
        }
        (purged, deferred, passes) = (purged + pass.purged, deferred + pass.deferred, passes + 1);
        assert!(passes <= SEEDED, "purging converges");
    }

    assert_eq!((purged, deferred), (997, 3), "only confirmed keys complete");
    assert_eq!(
        server.count("POST", &format!("/{BUCKET}")) - requests_before,
        passes,
        "each pass names its whole claim in one DeleteObjects request"
    );
    assert_eq!(server.count("DELETE", "/"), 0, "no single-object deletes");
    assert_eq!(
        remaining(case, workspace).await,
        refused,
        "refused keys keep their rows"
    );
    let stored = server.objects.lock().expect("bucket").len();
    assert_eq!(
        stored, REFUSED,
        "the bucket keeps only what it refused to delete"
    );
    fixture.model.finish().await.expect("fixture cleanup");
    server.finish().await;
}

/// The bucket-relative key an object of `workspace` is stored under.
fn key(workspace: &Uuid7, object: &Uuid7) -> String {
    format!(
        "workspaces/{}/objects/{}",
        workspace.as_str(),
        object.as_str()
    )
}

/// Stores each object in the bucket and records its due purge, as an
/// object's deletion records it under this storage's bucket reference.
async fn seed(case: &Case, server: &Server, workspace: &Uuid7, objects: &[Uuid7]) {
    {
        let mut stored = server.objects.lock().expect("bucket");
        for object in objects {
            stored.insert(format!("/{BUCKET}/{}", key(workspace, object)), vec![0]);
        }
    }
    let bucket_reference = sha256_hex(format!("https://{TIGRIS_HOST}/{BUCKET}").as_bytes());
    sqlx::query(
        "INSERT INTO runner.checkpoint_purges (checkpoint_object_id, workspace_id, bucket_reference, next_attempt_at, created_at, updated_at) SELECT id, $2, $3, now() - interval '1 minute', now(), now() FROM UNNEST($1::uuid[]) AS id",
    )
    .bind(objects)
    .bind(workspace)
    .bind(&bucket_reference)
    .execute(&mut *observer(case).await)
    .await
    .expect("due purges");
}

/// The objects of `workspace` whose purge rows remain.
async fn remaining(case: &Case, workspace: &Uuid7) -> BTreeSet<Uuid7> {
    sqlx::query_scalar::<_, Uuid7>(
        "SELECT checkpoint_object_id FROM runner.checkpoint_purges WHERE workspace_id = $1",
    )
    .bind(workspace)
    .fetch_all(&mut *observer(case).await)
    .await
    .expect("remaining purges")
    .into_iter()
    .collect()
}

/// The case database, for the rows a scenario seeds and reads beside the verbs.
async fn observer(case: &Case) -> sqlx::pool::PoolConnection<sqlx::Postgres> {
    case.held
        .fixtures
        .database
        .acquire()
        .await
        .expect("scenario observer")
}
