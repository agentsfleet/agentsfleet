//! Two concurrent tasks on one pull-request head never AB/BA deadlock when
//! their registration batches share an in-flight chunk alongside a new chunk.

use af_core::etag::sha256_hex;
use af_crypto::{checkpoint::CheckpointScope, checkpoint_digest, secret::SecretBytes};
use af_wire::durable_task::{
    CheckpointCommitInput, CheckpointContent, CheckpointEntry, CheckpointFile, CheckpointMode,
    CheckpointObject, CheckpointObjectStatus, CheckpointObjectsInput, CheckpointPage,
    CheckpointPageInput, CheckpointPlaintext, CheckpointPlan, CheckpointUpload,
    CheckpointUploadsInput,
};
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTasks, storage::chunk_cipher};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use zeroize::Zeroizing;

use super::{
    super::{
        super::fixture::{Case, exercise, id},
        checkpoint::{input, valid},
        checkpoint_remote::configured,
        checkpoint_server::Server,
    },
    fixture::{H0, IssuedTaskRun},
    shared_base::{base_request, plan, save, two_runs, version},
};

const CHUNK_A: &[u8] = b"shared chunk produced by both concurrent tasks";
const CHUNK_B: &[u8] = b"second shared chunk in task B's same batch";

// Value: protects=two tasks starting in the same second on one pull request
// head never hard-fail or AB/BA deadlock when one registers a batch containing
// an in-flight busy chunk beside a brand-new chunk; fails_when=a busy batch
// allocates new unverified rows that block the sibling's next batch or fails
// to return Reused once the sibling commits; why_new=live two-task drills hit
// concurrent object registration on shared pull request heads; seam=production
// plan, object registration, upload, page, and commit verbs on live Postgres.
#[tokio::test]
async fn test_integration_concurrent_tasks_do_not_deadlock_on_busy_objects() {
    exercise(concurrent_busy).await;
}

async fn concurrent_busy(case: &Case) {
    let (fixture, gh_server, [run_a, run_b]) = Box::pin(two_runs(case)).await;
    let bucket = Server::start().await;
    let tasks = configured(&fixture, &bucket).await;

    let base_plan = plan(&tasks, case, &run_a, base_request(case, &run_a))
        .await
        .expect("task A allocates shared base");
    let saved_base = save(&tasks, case, &run_a, &base_plan)
        .await
        .expect("task A saves shared base");
    let base_id = saved_base.base_id.clone().expect("saved base id");

    let mut req_a = input(
        &version(&run_a),
        case,
        CheckpointMode::Incremental,
        None,
        H0,
    );
    req_a.fencing_token = run_a.fence;
    req_a.base_id = Some(base_id.clone());
    req_a.new_bytes = 4096;
    req_a.logical_bytes = (CHUNK_A.len() + CHUNK_B.len()) as u64;
    req_a.entry_count = 2;
    let plan_a = plan(&tasks, case, &run_a, req_a)
        .await
        .expect("task A plans incremental save");

    let mut req_b = input(
        &version(&run_b),
        case,
        CheckpointMode::Incremental,
        None,
        H0,
    );
    req_b.fencing_token = run_b.fence;
    req_b.base_id = Some(base_id);
    req_b.new_bytes = 4096;
    req_b.logical_bytes = (CHUNK_A.len() + CHUNK_B.len()) as u64;
    req_b.entry_count = 2;
    let plan_b = plan(&tasks, case, &run_b, req_b)
        .await
        .expect("task B plans incremental save");

    // Task A registers CHUNK_A first (Missing, unverified).
    let [first_a]: [CheckpointObject; 1] =
        register_batch(&tasks, case, &run_a, &plan_a, &[CHUNK_A])
            .await
            .try_into()
            .expect("one object");
    assert!(matches!(first_a.status, CheckpointObjectStatus::Missing));

    // Task B registers [CHUNK_A, CHUNK_B] in one batch: because CHUNK_A is Busy,
    // CHUNK_B must also stay deferred/Busy rather than reserving an unverified
    // row that would deadlock Task A's second batch.
    let [busy_a, busy_b]: [CheckpointObject; 2] =
        register_batch(&tasks, case, &run_b, &plan_b, &[CHUNK_A, CHUNK_B])
            .await
            .try_into()
            .expect("two objects");
    assert!(matches!(busy_a.status, CheckpointObjectStatus::Busy));
    assert!(matches!(busy_b.status, CheckpointObjectStatus::Busy));

    // Task A now registers CHUNK_B in its second batch -> gets Missing (no deadlock!),
    // uploads both chunks, and commits cleanly.
    let [second_a]: [CheckpointObject; 1] =
        register_batch(&tasks, case, &run_a, &plan_a, &[CHUNK_B])
            .await
            .try_into()
            .expect("one object");
    assert!(matches!(second_a.status, CheckpointObjectStatus::Missing));
    upload_and_commit(
        &tasks,
        case,
        &run_a,
        &plan_a,
        &bucket,
        &[(&first_a, CHUNK_A), (&second_a, CHUNK_B)],
    )
    .await;

    // Task B retries [CHUNK_A, CHUNK_B] -> both are now Reused and Task B commits.
    let [reused_a, reused_b]: [CheckpointObject; 2] =
        register_batch(&tasks, case, &run_b, &plan_b, &[CHUNK_A, CHUNK_B])
            .await
            .try_into()
            .expect("two objects");
    assert!(matches!(reused_a.status, CheckpointObjectStatus::Reused));
    assert!(matches!(reused_b.status, CheckpointObjectStatus::Reused));
    commit_reused(&tasks, case, &run_b, &plan_b, &[reused_a, reused_b]).await;

    bucket.finish().await;
    gh_server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
}

async fn register_batch(
    tasks: &DurableTasks,
    case: &Case,
    run: &IssuedTaskRun,
    plan: &CheckpointPlan,
    payloads: &[&[u8]],
) -> Vec<CheckpointObject> {
    let objects = payloads
        .iter()
        .map(|bytes| CheckpointPlaintext {
            sha256: sha256_hex(bytes),
            size: bytes.len() as u64,
            kind: "file".into(),
        })
        .collect();
    tasks
        .register_checkpoint_objects(
            run.durable_run(&case.held.runner),
            &id(&plan.checkpoint_id),
            &valid(CheckpointObjectsInput {
                fencing_token: run.fence,
                durable_task: version(run),
                pin_id: plan.pin.id.clone(),
                objects,
            }),
        )
        .await
        .expect("register objects")
        .items
}

async fn upload_and_commit(
    tasks: &DurableTasks,
    case: &Case,
    run: &IssuedTaskRun,
    plan: &CheckpointPlan,
    bucket: &Server,
    items: &[(&CheckpointObject, &[u8])],
) {
    let mut frozen = Vec::new();
    let mut bodies = Vec::new();
    for (object, plaintext) in items {
        let nonce: [u8; af_crypto::NONCE_LEN] = BASE64_STANDARD
            .decode(object.nonce.as_ref().expect("nonce"))
            .expect("nonce bytes")
            .try_into()
            .expect("nonce len");
        let key = SecretBytes::new(
            BASE64_STANDARD
                .decode(object.data_key.as_ref().expect("key"))
                .expect("key bytes"),
        );
        let scope = CheckpointScope {
            workspace_id: &case.scope.workspace_id,
            repository: &object.repository,
            object_id: &id(&object.object_id),
            format_version: af_wire::durable_task::CHECKPOINT_FORMAT,
            compression: "",
        };
        let sealed = chunk_cipher(object.cipher)
            .seal(
                &key,
                &nonce,
                &scope.binding(),
                Zeroizing::new((*plaintext).to_vec()),
            )
            .expect("seal");
        frozen.push(CheckpointUpload {
            object_id: object.object_id.clone(),
            ciphertext_sha256: sha256_hex(&sealed),
            ciphertext_length: sealed.len() as u64,
        });
        bodies.push(sealed);
    }
    let signed = tasks
        .checkpoint_uploads(
            run.durable_run(&case.held.runner),
            &id(&plan.checkpoint_id),
            &valid(CheckpointUploadsInput {
                fencing_token: run.fence,
                durable_task: version(run),
                pin_id: plan.pin.id.clone(),
                objects: frozen,
            }),
        )
        .await
        .expect("freeze uploads")
        .items;
    for (object, body) in signed.iter().zip(bodies) {
        let transfer = object.transfer.as_ref().expect("signed upload url");
        let mut req = bucket.client.put(&transfer.url);
        for (name, value) in &transfer.headers {
            req = req.header(name, value);
        }
        let resp = req.body(body).send().await.expect("PUT object");
        assert!(resp.status().is_success(), "PUT status {}", resp.status());
    }
    let uploaded: Vec<String> = items.iter().map(|(o, _)| o.object_id.clone()).collect();
    let objects: Vec<CheckpointObject> = items.iter().map(|(o, _)| (*o).clone()).collect();
    commit_with(tasks, case, run, plan, &objects, uploaded).await;
}

async fn commit_reused(
    tasks: &DurableTasks,
    case: &Case,
    run: &IssuedTaskRun,
    plan: &CheckpointPlan,
    objects: &[CheckpointObject],
) {
    commit_with(tasks, case, run, plan, objects, Vec::new()).await;
}

async fn commit_with(
    tasks: &DurableTasks,
    case: &Case,
    run: &IssuedTaskRun,
    plan: &CheckpointPlan,
    objects: &[CheckpointObject],
    uploaded: Vec<String>,
) {
    let obj_a = objects.first().expect("first object");
    let obj_b = objects.get(1).expect("second object");
    let entries = vec![
        CheckpointEntry::File(CheckpointFile {
            path: "a.txt".into(),
            executable: false,
            size: CHUNK_A.len() as u64,
            content: CheckpointContent::Chunked {
                objects: vec![obj_a.object_id.clone()],
            },
            tier: af_wire::durable_task::CheckpointTier::Required,
        }),
        CheckpointEntry::File(CheckpointFile {
            path: "b.txt".into(),
            executable: false,
            size: CHUNK_B.len() as u64,
            content: CheckpointContent::Chunked {
                objects: vec![obj_b.object_id.clone()],
            },
            tier: af_wire::durable_task::CheckpointTier::Required,
        }),
    ];
    let contents = CheckpointPage {
        page_number: 0,
        entries,
        history_objects: vec![],
        cache_trimmed: false,
    };
    let digest = sha256_hex(&serde_json::to_vec(&contents).expect("page JSON"));
    let page = plan.page_ids.first().expect("page id");
    let checkpoint = id(&plan.checkpoint_id);
    let owner = run.durable_run(&case.held.runner);
    tasks
        .write_checkpoint_page(
            owner,
            &checkpoint,
            &id(page),
            &valid(CheckpointPageInput {
                fencing_token: run.fence,
                durable_task: version(run),
                pin_id: plan.pin.id.clone(),
                digest: digest.clone(),
                contents,
            }),
        )
        .await
        .expect("write page");
    tasks
        .commit_checkpoint(
            owner,
            &checkpoint,
            &valid(CheckpointCommitInput {
                fencing_token: run.fence,
                durable_task: version(run),
                pin_id: plan.pin.id.clone(),
                manifest_root: checkpoint_digest::manifest_root([(page.as_str(), digest.as_str())]),
                history_digest: checkpoint_digest::history_root([]),
                covered_input_sequence: 0,
                effect_watermark: 0,
                uploaded,
            }),
        )
        .await
        .expect("commit checkpoint");
}
