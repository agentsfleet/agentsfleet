//! Upload, seal, commit, and stream helpers for checkpoint-file integration tests.
#![expect(
    clippy::expect_used,
    reason = "integration test fixture preconditions fail loudly"
)]

use af_core::etag::sha256_hex;
use af_crypto::{checkpoint_digest, secret::Zeroizing};
use af_wire::durable_task::{
    CheckpointCipher, CheckpointCommitInput, CheckpointContent, CheckpointEntry, CheckpointFile,
    CheckpointMode, CheckpointObject, CheckpointObjectsInput, CheckpointPage, CheckpointPageInput,
    CheckpointPlaintext, CheckpointPlan, CheckpointTier, CheckpointUpload, CheckpointUploadsInput,
    DecisionDurableTaskVersion,
};
use afd_fleet::durable_task::{CheckpointFileReader, DurableTaskLifecycle as _, DurableTasks};
use futures_util::TryStreamExt as _;

use super::super::{
    super::fixture::{Case, id},
    checkpoint::{input, valid},
    checkpoint_server::Server,
};

pub(super) struct SealedBatch {
    pub(super) ordered: Vec<CheckpointObject>,
    pub(super) sealed: Vec<(String, Vec<u8>)>,
    pub(super) specs: Vec<CheckpointUpload>,
}

pub(super) async fn read_all(
    reader: CheckpointFileReader,
    start: usize,
    end: usize,
) -> afd_fleet::Result<Vec<u8>> {
    let stream = reader.stream(start, end).await?;
    let chunks: Vec<bytes::Bytes> = stream.try_collect().await?;
    let mut out = Vec::new();
    for chunk in chunks {
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

#[expect(
    clippy::too_many_arguments,
    reason = "fixture helper mirrors CheckpointPlanInput fields directly"
)]
pub(super) async fn plan_generation(
    case: &Case,
    tasks: &DurableTasks,
    task: &DecisionDurableTaskVersion,
    mode: CheckpointMode,
    base_id: Option<String>,
    parent: Option<String>,
    uploads: &[&[u8]],
    logical_bytes: u64,
    entry_count: u32,
) -> CheckpointPlan {
    let mut request = input(task, case, mode, base_id, &"0".repeat(40));
    request.parent = parent;
    request.new_bytes = uploads
        .iter()
        .map(|b| af_chunk_store::stored_ceiling(b.len() as u64, CheckpointCipher::Aes256Gcm))
        .sum();
    request.logical_bytes = logical_bytes;
    request.entry_count = entry_count;
    tasks
        .plan_checkpoint(case.run(), &valid(request))
        .await
        .expect("plan checkpoint generation")
}

pub(super) async fn seal_and_upload(
    case: &Case,
    tasks: &DurableTasks,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    server: &Server,
    items: &[(&str, &[u8])],
) -> Vec<CheckpointObject> {
    let plaintexts: Vec<CheckpointPlaintext> = items
        .iter()
        .map(|(kind, bytes)| CheckpointPlaintext {
            sha256: sha256_hex(bytes),
            size: bytes.len() as u64,
            kind: (*kind).to_owned(),
        })
        .collect();
    let reg = CheckpointObjectsInput {
        fencing_token: case.run().fencing_token,
        durable_task: task.clone(),
        pin_id: plan.pin.id.clone(),
        objects: plaintexts.clone(),
    };
    let registered = tasks
        .register_checkpoint_objects(case.run(), &id(&plan.checkpoint_id), &valid(reg))
        .await
        .expect("register checkpoint objects");
    let batch = seal_items(case, &registered.items, items, &plaintexts);
    upload_signed(case, tasks, task, plan, server, batch.specs, &batch.sealed).await;
    batch.ordered
}

fn seal_items(
    case: &Case,
    registered: &[CheckpointObject],
    items: &[(&str, &[u8])],
    plaintexts: &[CheckpointPlaintext],
) -> SealedBatch {
    let mut ordered = Vec::with_capacity(items.len());
    let mut sealed = Vec::with_capacity(items.len());
    let mut specs = Vec::with_capacity(items.len());
    for ((_, bytes), expected) in items.iter().zip(plaintexts) {
        let mut obj = registered
            .iter()
            .find(|o| o.plaintext.kind == expected.kind && o.plaintext.sha256 == expected.sha256)
            .expect("registered object match")
            .clone();
        let ct = af_chunk_store::seal(
            &case.scope.workspace_id,
            &mut obj,
            Zeroizing::new((*bytes).to_vec()),
        )
        .expect("seal checkpoint object");
        specs.push(CheckpointUpload {
            object_id: obj.object_id.clone(),
            ciphertext_sha256: sha256_hex(&ct),
            ciphertext_length: ct.len() as u64,
        });
        sealed.push((obj.object_id.clone(), ct));
        ordered.push(obj);
    }
    SealedBatch {
        ordered,
        sealed,
        specs,
    }
}

async fn upload_signed(
    case: &Case,
    tasks: &DurableTasks,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    server: &Server,
    specs: Vec<CheckpointUpload>,
    sealed: &[(String, Vec<u8>)],
) {
    let req = CheckpointUploadsInput {
        fencing_token: case.run().fencing_token,
        durable_task: task.clone(),
        pin_id: plan.pin.id.clone(),
        objects: specs,
    };
    let signed = tasks
        .checkpoint_uploads(case.run(), &id(&plan.checkpoint_id), &valid(req))
        .await
        .expect("presign checkpoint uploads");
    for item in &signed.items {
        let transfer = item.transfer.as_ref().expect("upload transfer");
        let (_, body) = sealed
            .iter()
            .find(|(oid, _)| oid == &item.object_id)
            .expect("sealed ciphertext match");
        let mut put = server.client.put(&transfer.url).body(body.clone());
        for (name, value) in &transfer.headers {
            put = put.header(name, value);
        }
        let resp = put.send().await.expect("upload PUT");
        assert!(resp.status().is_success(), "PUT status {}", resp.status());
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "fixture commit helper passes manifest page fields explicitly"
)]
pub(super) async fn write_and_commit(
    case: &Case,
    tasks: &DurableTasks,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    entries: Vec<CheckpointEntry>,
    history_objects: Vec<String>,
    uploaded: Vec<String>,
    history_digests: &[(&str, &str, u64)],
) -> CheckpointPlan {
    let (page_id, digest) =
        write_single_page(case, tasks, task, plan, entries, history_objects).await;
    let commit = CheckpointCommitInput {
        fencing_token: case.run().fencing_token,
        durable_task: task.clone(),
        pin_id: plan.pin.id.clone(),
        manifest_root: checkpoint_digest::manifest_root([(page_id.as_str(), digest.as_str())]),
        history_digest: checkpoint_digest::history_root(history_digests.iter().copied()),
        covered_input_sequence: 0,
        effect_watermark: 0,
        uploaded,
    };
    tasks
        .commit_checkpoint(case.run(), &id(&plan.checkpoint_id), &valid(commit))
        .await
        .expect("commit checkpoint")
}

async fn write_single_page(
    case: &Case,
    tasks: &DurableTasks,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    entries: Vec<CheckpointEntry>,
    history_objects: Vec<String>,
) -> (String, String) {
    let page_id = plan.page_ids.first().expect("allocated page").clone();
    let contents = CheckpointPage {
        page_number: 0,
        entries,
        history_objects,
        cache_trimmed: false,
    };
    let digest = sha256_hex(&serde_json::to_vec(&contents).expect("page json"));
    let input = CheckpointPageInput {
        fencing_token: case.run().fencing_token,
        durable_task: task.clone(),
        pin_id: plan.pin.id.clone(),
        digest: digest.clone(),
        contents,
    };
    tasks
        .write_checkpoint_page(
            case.run(),
            &id(&plan.checkpoint_id),
            &id(&page_id),
            &valid(input),
        )
        .await
        .expect("write checkpoint page");
    (page_id, digest)
}

pub(super) fn file_entry(
    path: &str,
    size: u64,
    executable: bool,
    tier: CheckpointTier,
    content: CheckpointContent,
) -> CheckpointEntry {
    CheckpointEntry::File(CheckpointFile {
        path: path.to_owned(),
        executable,
        size,
        tier,
        content,
    })
}
