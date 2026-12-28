//! Statement and pool-checkout cost proofs for durable-task checkpoint
//! write-cycle folding (`commit`, `transfer::uploads`, `objects`, `page`).
#![expect(
    clippy::expect_used,
    reason = "integration cost suite fails loudly on unmet preconditions"
)]

mod base;
mod incremental;

use af_core::etag::sha256_hex;
use af_crypto::{checkpoint::CheckpointScope, checkpoint_digest, secret::SecretBytes};
use af_wire::durable_task::{
    CheckpointCipher, CheckpointCommitInput, CheckpointMode, CheckpointObject, CheckpointPage,
    CheckpointPageInput, CheckpointPlan, DecisionDurableTaskVersion,
};
use afd_db::test_util::statements::{Ran, Window, counted_database, transactions_begun};
use afd_fleet::{
    durable_task::{DurableTaskLifecycle as _, DurableTasks, storage::chunk_cipher},
    run::{RunLimits, save_ceilings::SaveCeilings},
};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use zeroize::Zeroizing;

use super::{
    super::fixture::{Case, id},
    checkpoint::{input, valid},
    checkpoint_remote::configured_with_limits,
    checkpoint_server::Server,
    fixture::Decisions,
};

const FIRST_PAYLOAD: &[u8] = b"durable task repair payload";
const SECOND_PAYLOAD: &[u8] = b"second warm payload";

fn encrypt(case: &Case, object: &CheckpointObject, plaintext: &[u8]) -> Vec<u8> {
    let nonce: [u8; af_crypto::NONCE_LEN] = BASE64_STANDARD
        .decode(object.nonce.as_ref().expect("nonce"))
        .expect("nonce encoding")
        .try_into()
        .expect("nonce size");
    let key = SecretBytes::new(
        BASE64_STANDARD
            .decode(object.data_key.as_ref().expect("key"))
            .expect("key encoding"),
    );
    let scope = CheckpointScope {
        workspace_id: &case.scope.workspace_id,
        repository: &object.repository,
        object_id: &id(&object.object_id),
        format_version: af_wire::durable_task::CHECKPOINT_FORMAT,
        compression: "",
    };
    chunk_cipher(object.cipher)
        .seal(
            &key,
            &nonce,
            &scope.binding(),
            Zeroizing::new(plaintext.to_vec()),
        )
        .expect("seal")
}

async fn plan_for(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    mode: CheckpointMode,
    base_id: Option<String>,
    head: &str,
    dimensions: (u64, u64, u32),
) -> CheckpointPlan {
    let mut request = input(task, case, mode, base_id, head);
    request.new_bytes = dimensions.0;
    request.logical_bytes = dimensions.1;
    request.entry_count = dimensions.2;
    tasks
        .plan_checkpoint(case.run(), &valid(request))
        .await
        .expect("plan checkpoint")
}

async fn measure<T>(
    case: &Case,
    owner: &afd_db::Db,
    work: impl Future<Output = T>,
) -> (T, Ran, u64, u64) {
    let db = &case.held.fixtures.database;
    let acq = db.acquires();
    let tx = transactions_begun(owner).await;
    let window = Window::open(owner).await;
    let output = work.await;
    let ran = window.close().await;
    let acquires = db.acquires() - acq;
    let begun = transactions_begun(owner).await - tx;
    (output, ran, acquires, begun)
}

async fn put_object(server: &Server, item: &CheckpointObject, ciphertext: Vec<u8>) {
    let transfer = item.transfer.as_ref().expect("transfer");
    let mut put = server.client.put(&transfer.url).body(ciphertext);
    for (name, value) in &transfer.headers {
        put = put.header(name, value);
    }
    assert_eq!(put.send().await.expect("put").status(), 200);
}

fn page_input(
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    contents: CheckpointPage,
) -> (String, garde::Valid<CheckpointPageInput>) {
    let digest = sha256_hex(&serde_json::to_vec(&contents).expect("json"));
    let req = valid(CheckpointPageInput {
        fencing_token: case.run().fencing_token,
        durable_task: task.clone(),
        pin_id: plan.pin.id.clone(),
        digest: digest.clone(),
        contents,
    });
    (digest, req)
}

fn commit_input(
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    page_id: &str,
    page_digest: &str,
    uploaded: Vec<String>,
) -> garde::Valid<CheckpointCommitInput> {
    valid(CheckpointCommitInput {
        fencing_token: case.run().fencing_token,
        durable_task: task.clone(),
        pin_id: plan.pin.id.clone(),
        manifest_root: checkpoint_digest::manifest_root([(page_id, page_digest)]),
        history_digest: checkpoint_digest::history_root([]),
        covered_input_sequence: 0,
        effect_watermark: 0,
        uploaded,
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_durable_task_checkpoint_write_cycle_cost() {
    let (lane, owner) = counted_database().await;
    let server = Server::start().await;
    let case = Case::create(&lane).await;
    let fixture = Decisions::create(&case).await;
    let task = fixture.bind_goal().await;
    let charged_50 = af_chunk_store::stored_ceiling(50, CheckpointCipher::default());
    let tasks = configured_with_limits(
        &fixture,
        &server,
        &RunLimits {
            save_ceilings: SaveCeilings {
                task_increment: charged_50,
                ..SaveCeilings::default()
            },
            ..RunLimits::default()
        },
    )
    .await;
    let head0 = "0".repeat(40);
    let budget =
        af_chunk_store::stored_ceiling(FIRST_PAYLOAD.len() as u64, CheckpointCipher::default());
    let base_plan = plan_for(
        &tasks,
        &case,
        &task,
        CheckpointMode::RetainBase,
        None,
        &head0,
        (budget, FIRST_PAYLOAD.len() as u64, 1),
    )
    .await;
    let object =
        base::assert_base_objects_and_uploads(&case, &owner, &tasks, &server, &task, &base_plan)
            .await;
    let base = base::assert_base_page_and_commit(
        &case,
        &owner,
        &tasks,
        &task,
        &base_plan,
        object.object_id,
    )
    .await;
    incremental::assert_incremental_cost(
        &case,
        &owner,
        &tasks,
        &server,
        &task,
        base.base_id.clone(),
        &head0,
    )
    .await;
    incremental::assert_resumed_cost(&case, &owner, &tasks, &task, base.base_id, &head0).await;

    owner.close().await;
    fixture.model.finish().await.expect("model cleanup");
    server.finish().await;
    case.held.fixtures.cleanup().await;
    lane.cleanup().await;
}
