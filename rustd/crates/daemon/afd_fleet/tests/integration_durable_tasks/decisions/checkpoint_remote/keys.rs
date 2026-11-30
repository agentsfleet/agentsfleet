//! A capture's frames carry the workspace's key, so a restore whose key is gone,
//! or is not the one that sealed the objects, reads nothing, and an upload with
//! no key signs nothing.

use af_core::error_code;
use af_wire::durable_task::{
    CheckpointAuthorizationInput, CheckpointPlan, CheckpointReadQuery, CheckpointTransferPurpose,
    CheckpointUpload, CheckpointUploadsInput, DecisionDurableTaskVersion,
};
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTasks};
use afd_vault::{CHECKPOINT_KEY_NAME, SecretBody, SecretName};
use serde_json::value::RawValue;

use super::{
    super::{
        super::fixture::{Case, exercise, id},
        checkpoint::valid,
        checkpoint_server::Server,
        fixture::Decisions,
    },
    allocate, configured, encrypt, publish, upload,
};

/// Sixty-four hex digits that are not the key the daemon wrote.
const FOREIGN_KEY: &str = "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";

// Value: protects=a restore never hands out frames the workspace's present key
// did not seal, a lost key retires what it sealed, and an upload with no key
// signs nothing; fails_when=a restore frame carries a key that cannot open its
// object, a restore with no key offers the old generation again, or an upload
// is signed with no key to seal under; why_new=the key arms of the capture
// frames had no case; seam=the production task verbs over live Postgres and the
// SDK fixture.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_capture_is_read_only_under_the_key_that_sealed_it_and_uploaded_only_under_one() {
    exercise(faults).await;
}

#[expect(
    clippy::future_not_send,
    reason = "a thread-local trace `Capture` lives across `.await`; one thread polls it"
)]
async fn faults(case: &Case) {
    let server = Server::start().await;
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let tasks = configured(&fixture, &server).await;
    let plaintext = b"private repair state";
    let (plan, object) = allocate(case, &tasks, &task, plaintext).await;
    let ciphertext = encrypt(case, &object, plaintext);
    upload(case, &tasks, &task, &plan, &object, &ciphertext, &server).await;
    publish(
        case,
        &tasks,
        &task,
        &plan,
        &object.object_id,
        plaintext.len() as u64,
    )
    .await;

    let foreign = RawValue::from_string(format!(r#"{{"key":"{FOREIGN_KEY}"}}"#)).expect("JSON");
    fixture
        .vault
        .replace(
            &case.scope.workspace_id,
            &SecretName::parse(CHECKPOINT_KEY_NAME).expect("name"),
            &SecretBody::parse(&foreign).expect("a key document"),
        )
        .await
        .expect("the key is replaced behind the daemon");
    let refused = restored(case, &tasks, &task, &plan).await;
    assert_eq!(
        refused,
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE,
        "a key that did not seal the object serves no frame"
    );
    assert_eq!(
        generations(case).await,
        1,
        "the generation is left in place"
    );

    delete_key(case).await;
    let refused = restored(case, &tasks, &task, &plan).await;
    assert_eq!(
        refused,
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE,
        "a lost key serves no frame"
    );
    assert_eq!(
        generations(case).await,
        0,
        "what the lost key sealed is retired"
    );

    let (plan, object) = allocate(case, &tasks, &task, plaintext).await;
    delete_key(case).await;
    let unsigned = tasks
        .checkpoint_uploads(
            case.run(),
            &id(&plan.checkpoint_id),
            &valid(CheckpointUploadsInput {
                fencing_token: case.run().fencing_token,
                durable_task: task.clone(),
                pin_id: plan.pin.id.clone(),
                objects: vec![CheckpointUpload {
                    object_id: object.object_id.clone(),
                    ciphertext_sha256: af_core::etag::sha256_hex(&ciphertext),
                    ciphertext_length: ciphertext.len() as u64,
                }],
            }),
        )
        .await
        .expect_err("no key, so nothing to seal under");
    assert_eq!(
        unsigned.code(),
        error_code::DURABLE_TASK_STORAGE_UNAVAILABLE
    );
    fixture.model.finish().await.expect("model cleanup");
    server.finish().await;
}

/// The code `plan`'s restore is refused with, after its bootstrap was answered.
async fn restored(
    case: &Case,
    tasks: &DurableTasks,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
) -> error_code::ErrorCode {
    let checkpoint = id(&plan.checkpoint_id);
    let bootstrap = tasks
        .checkpoint_authorizations(
            case.run(),
            &checkpoint,
            &valid(CheckpointAuthorizationInput {
                fencing_token: case.run().fencing_token,
                durable_task: task.clone(),
                purpose: CheckpointTransferPurpose::Restore,
                pin_id: None,
                object_ids: vec![],
            }),
        )
        .await
        .expect("the restore bootstrap names the generation");
    tasks
        .checkpoint_objects(
            case.run(),
            &checkpoint,
            &valid(CheckpointReadQuery {
                fencing_token: case.run().fencing_token,
                pin_id: bootstrap.plan.pin.id,
                starting_after: None,
            }),
        )
        .await
        .expect_err("the frames are refused")
        .code()
}

/// The checkpoint generations the case's workspace holds.
async fn generations(case: &Case) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM runner.checkpoints WHERE workspace_id = $1")
        .bind(&case.scope.workspace_id)
        .fetch_one(
            &mut *case
                .held
                .fixtures
                .database
                .acquire()
                .await
                .expect("observer"),
        )
        .await
        .expect("the generation count")
}

/// The workspace's key row, gone.
async fn delete_key(case: &Case) {
    let gone = sqlx::query("DELETE FROM vault.secrets WHERE workspace_id = $1 AND key_name = $2")
        .bind(&case.scope.workspace_id)
        .bind(CHECKPOINT_KEY_NAME)
        .execute(
            &mut *case
                .held
                .fixtures
                .database
                .acquire()
                .await
                .expect("observer"),
        )
        .await
        .expect("the key row is deleted");
    assert_eq!(gone.rows_affected(), 1);
}
