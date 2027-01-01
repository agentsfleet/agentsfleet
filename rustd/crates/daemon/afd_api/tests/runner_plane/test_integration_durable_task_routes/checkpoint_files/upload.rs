//! Sealing, uploading, and committing a sample checkpoint for HTTP file tests.

use af_core::{etag::sha256_hex, id::Uuid7};
use af_crypto::{checkpoint_digest, secret::Zeroizing};
use af_wire::durable_task::{
    CHECKPOINT_FORMAT, CheckpointCipher, CheckpointCommitInput, CheckpointContent, CheckpointEntry,
    CheckpointFile, CheckpointMode, CheckpointObject, CheckpointObjectsInput, CheckpointPage,
    CheckpointPageInput, CheckpointPlaintext, CheckpointPlan, CheckpointPlanInput, CheckpointTier,
    CheckpointUpload, CheckpointUploadsInput, DecisionDurableTaskVersion,
};
use afd_db::test_util::mint_id;
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTaskRun, DurableTasks};

use super::super::binding::Bound;
use super::r2::LocalR2;

struct SealedBatch {
    ordered: Vec<CheckpointObject>,
    sealed: Vec<(String, Vec<u8>)>,
    uploads: Vec<CheckpointUpload>,
}

fn task_version(bound: &Bound) -> DecisionDurableTaskVersion {
    serde_json::from_value(bound.version()).expect("bound task version")
}

pub(super) async fn plan_sample(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    bound: &Bound,
    bundle: &[u8],
    c1: &[u8],
    c2: &[u8],
    history: &[u8],
) -> CheckpointPlan {
    let new_bytes: u64 = [bundle, c1, c2, history]
        .iter()
        .map(|b| af_chunk_store::stored_ceiling(b.len() as u64, CheckpointCipher::Aes256Gcm))
        .sum();
    let input = garde::Unvalidated::new(CheckpointPlanInput {
        fencing_token: run.fencing_token,
        operation_id: mint_id().into(),
        durable_task: task_version(bound),
        mode: CheckpointMode::Incremental,
        parent: None,
        base_id: None,
        commit_oid: None,
        format_version: CHECKPOINT_FORMAT,
        toolbox_digest: "3".repeat(64),
        sandbox: None,
        page_count: 1,
        new_bytes,
        logical_bytes: (bundle.len() + c1.len() + c2.len()) as u64,
        entry_count: 5,
    })
    .validate()
    .expect("valid plan input");
    tasks
        .plan_checkpoint(run, &input)
        .await
        .expect("plan sample checkpoint")
}

pub(super) async fn upload_all(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    workspace: &Uuid7,
    bound: &Bound,
    plan: &CheckpointPlan,
    r2: &LocalR2,
    items: &[(&str, &[u8])],
) -> Vec<CheckpointObject> {
    let checkpoint = Uuid7::parse(&plan.checkpoint_id).expect("checkpoint id");
    let plaintexts: Vec<CheckpointPlaintext> = items
        .iter()
        .map(|(kind, bytes)| CheckpointPlaintext {
            sha256: sha256_hex(bytes),
            size: bytes.len() as u64,
            kind: (*kind).to_owned(),
        })
        .collect();
    let reg = garde::Unvalidated::new(CheckpointObjectsInput {
        fencing_token: run.fencing_token,
        durable_task: task_version(bound),
        pin_id: plan.pin.id.clone(),
        objects: plaintexts.clone(),
    })
    .validate()
    .expect("register input");
    let registered = tasks
        .register_checkpoint_objects(run, &checkpoint, &reg)
        .await
        .expect("register sample objects");
    let batch = seal_all(workspace, &registered.items, items, &plaintexts);
    put_batch(
        tasks,
        run,
        bound,
        plan,
        &checkpoint,
        r2,
        batch.uploads,
        &batch.sealed,
    )
    .await;
    batch.ordered
}

#[expect(
    clippy::too_many_arguments,
    reason = "fixture upload helper passes checkpoint coordinates explicitly"
)]
async fn put_batch(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    bound: &Bound,
    plan: &CheckpointPlan,
    checkpoint: &Uuid7,
    r2: &LocalR2,
    uploads: Vec<CheckpointUpload>,
    sealed: &[(String, Vec<u8>)],
) {
    let up = garde::Unvalidated::new(CheckpointUploadsInput {
        fencing_token: run.fencing_token,
        durable_task: task_version(bound),
        pin_id: plan.pin.id.clone(),
        objects: uploads,
    })
    .validate()
    .expect("upload input");
    let signed = tasks
        .checkpoint_uploads(run, checkpoint, &up)
        .await
        .expect("presign sample uploads");
    for item in &signed.items {
        let transfer = item.transfer.as_ref().expect("transfer");
        let (_, body) = sealed
            .iter()
            .find(|(oid, _)| oid == &item.object_id)
            .expect("sealed body");
        let mut req = r2.client.put(&transfer.url).body(body.clone());
        for (name, value) in &transfer.headers {
            req = req.header(name, value);
        }
        let resp = req.send().await.expect("r2 put");
        assert!(resp.status().is_success(), "r2 put {}", resp.status());
    }
}

fn seal_all(
    workspace: &Uuid7,
    registered: &[CheckpointObject],
    items: &[(&str, &[u8])],
    plaintexts: &[CheckpointPlaintext],
) -> SealedBatch {
    let mut ordered = Vec::with_capacity(items.len());
    let mut sealed = Vec::with_capacity(items.len());
    let mut uploads = Vec::with_capacity(items.len());
    for ((_, bytes), expected) in items.iter().zip(plaintexts) {
        let mut obj = registered
            .iter()
            .find(|o| o.plaintext.kind == expected.kind && o.plaintext.sha256 == expected.sha256)
            .expect("registered object")
            .clone();
        let body = af_chunk_store::seal(workspace, &mut obj, Zeroizing::new((*bytes).to_vec()))
            .expect("seal object");
        uploads.push(CheckpointUpload {
            object_id: obj.object_id.clone(),
            ciphertext_sha256: sha256_hex(&body),
            ciphertext_length: body.len() as u64,
        });
        sealed.push((obj.object_id.clone(), body));
        ordered.push(obj);
    }
    SealedBatch {
        ordered,
        sealed,
        uploads,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "helper assembles sample manifest page from four distinct objects"
)]
pub(super) async fn commit_page(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    bound: &Bound,
    plan: &CheckpointPlan,
    b_obj: &CheckpointObject,
    o1: &CheckpointObject,
    o2: &CheckpointObject,
    h_obj: &CheckpointObject,
) {
    let checkpoint = Uuid7::parse(&plan.checkpoint_id).expect("checkpoint id");
    let (page_id, digest) =
        write_sample_page(tasks, run, bound, plan, &checkpoint, b_obj, o1, o2, h_obj).await;
    let commit_input = garde::Unvalidated::new(CheckpointCommitInput {
        fencing_token: run.fencing_token,
        durable_task: task_version(bound),
        pin_id: plan.pin.id.clone(),
        manifest_root: checkpoint_digest::manifest_root([(page_id.as_str(), digest.as_str())]),
        history_digest: checkpoint_digest::history_root([(
            h_obj.object_id.as_str(),
            h_obj.plaintext.sha256.as_str(),
            h_obj.plaintext.size,
        )]),
        covered_input_sequence: 0,
        effect_watermark: 0,
        uploaded: vec![
            b_obj.object_id.clone(),
            o1.object_id.clone(),
            o2.object_id.clone(),
            h_obj.object_id.clone(),
        ],
    })
    .validate()
    .expect("valid commit");
    tasks
        .commit_checkpoint(run, &checkpoint, &commit_input)
        .await
        .expect("commit sample checkpoint");
}

#[expect(
    clippy::too_many_arguments,
    reason = "helper writes the single manifest page for the sample checkpoint"
)]
async fn write_sample_page(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    bound: &Bound,
    plan: &CheckpointPlan,
    checkpoint: &Uuid7,
    b_obj: &CheckpointObject,
    o1: &CheckpointObject,
    o2: &CheckpointObject,
    h_obj: &CheckpointObject,
) -> (String, String) {
    let page_id = plan.page_ids.first().expect("page id").clone();
    let contents = sample_page(b_obj, o1, o2, h_obj);
    let digest = sha256_hex(&serde_json::to_vec(&contents).expect("page json"));
    let page_input = garde::Unvalidated::new(CheckpointPageInput {
        fencing_token: run.fencing_token,
        durable_task: task_version(bound),
        pin_id: plan.pin.id.clone(),
        digest: digest.clone(),
        contents,
    })
    .validate()
    .expect("valid page");
    tasks
        .write_checkpoint_page(
            run,
            checkpoint,
            &Uuid7::parse(&page_id).expect("page"),
            &page_input,
        )
        .await
        .expect("write sample page");
    (page_id, digest)
}

fn sample_page(
    b_obj: &CheckpointObject,
    o1: &CheckpointObject,
    o2: &CheckpointObject,
    h_obj: &CheckpointObject,
) -> CheckpointPage {
    CheckpointPage {
        page_number: 0,
        entries: vec![
            CheckpointEntry::Directory {
                path: "dir".to_owned(),
            },
            CheckpointEntry::File(CheckpointFile {
                path: "dir/nested.txt".to_owned(),
                executable: false,
                size: 18,
                tier: CheckpointTier::Required,
                content: CheckpointContent::Packed {
                    bundle_object_id: b_obj.object_id.clone(),
                    offset: 0,
                    length: 18,
                },
            }),
            CheckpointEntry::File(CheckpointFile {
                path: "empty.txt".to_owned(),
                executable: false,
                size: 0,
                tier: CheckpointTier::Required,
                content: CheckpointContent::Chunked { objects: vec![] },
            }),
            CheckpointEntry::Symlink {
                path: "link".to_owned(),
                target: "dir/nested.txt".to_owned(),
            },
            CheckpointEntry::File(CheckpointFile {
                path: "report.txt".to_owned(),
                executable: false,
                size: 16,
                tier: CheckpointTier::Required,
                content: CheckpointContent::Chunked {
                    objects: vec![o1.object_id.clone(), o2.object_id.clone()],
                },
            }),
        ],
        history_objects: vec![h_obj.object_id.clone()],
        cache_trimmed: false,
    }
}
