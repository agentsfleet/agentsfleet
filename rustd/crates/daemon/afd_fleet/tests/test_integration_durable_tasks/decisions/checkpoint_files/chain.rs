//! Three-generation sealed checkpoint chain fixture for file-reader tests.
#![expect(
    clippy::expect_used,
    reason = "integration test fixture preconditions fail loudly"
)]

use af_wire::durable_task::{
    CheckpointContent, CheckpointEntry, CheckpointMode, CheckpointObject, CheckpointPlan,
    CheckpointTier, DecisionDurableTaskVersion,
};
use afd_fleet::durable_task::DurableTasks;

use super::super::{super::fixture::Case, checkpoint_server::Server};
use super::upload::{file_entry, plan_generation, seal_and_upload, write_and_commit};

pub(super) struct SeededChain {
    pub(super) chunk_ids: [String; 3],
    pub(super) history_id: String,
}

pub(super) async fn seed_three_generation_chain(
    case: &Case,
    tasks: &DurableTasks,
    task: &DecisionDurableTaskVersion,
    server: &Server,
) -> SeededChain {
    let base = commit_base(case, tasks, task, server).await;
    let (inc, chunk_ids, history_id) = commit_incremental(case, tasks, task, server, &base).await;
    let _delta = commit_delta(case, tasks, task, server, &base, &inc).await;
    SeededChain {
        chunk_ids,
        history_id,
    }
}

pub(super) async fn seed_single_file_checkpoint(
    case: &Case,
    tasks: &DurableTasks,
    task: &DecisionDurableTaskVersion,
    server: &Server,
    path: &str,
    bytes: &[u8],
) -> (CheckpointPlan, CheckpointObject) {
    let base_plan = plan_generation(
        case,
        tasks,
        task,
        CheckpointMode::RetainBase,
        None,
        None,
        &[],
        0,
        0,
    )
    .await;
    let base = write_and_commit(case, tasks, task, &base_plan, vec![], vec![], vec![], &[]).await;
    let plan = plan_generation(
        case,
        tasks,
        task,
        CheckpointMode::Incremental,
        base.base_id,
        None,
        &[bytes],
        bytes.len() as u64,
        1,
    )
    .await;
    let [obj]: [CheckpointObject; 1] =
        seal_and_upload(case, tasks, task, &plan, server, &[("file", bytes)])
            .await
            .try_into()
            .expect("one uploaded object");
    let content = CheckpointContent::Chunked {
        objects: vec![obj.object_id.clone()],
    };
    let entry = file_entry(
        path,
        bytes.len() as u64,
        false,
        CheckpointTier::Required,
        content,
    );
    let committed = write_and_commit(
        case,
        tasks,
        task,
        &plan,
        vec![entry],
        vec![],
        vec![obj.object_id.clone()],
        &[],
    )
    .await;
    (committed, obj)
}

async fn commit_base(
    case: &Case,
    tasks: &DurableTasks,
    task: &DecisionDurableTaskVersion,
    server: &Server,
) -> CheckpointPlan {
    let (b_bytes, r_bytes) = (b"base-content", b"will-be-removed");
    let logical = (b_bytes.len() + r_bytes.len()) as u64;
    let plan = plan_generation(
        case,
        tasks,
        task,
        CheckpointMode::RetainBase,
        None,
        None,
        &[b_bytes, r_bytes],
        logical,
        3,
    )
    .await;
    let [b_obj, r_obj]: [CheckpointObject; 2] = seal_and_upload(
        case,
        tasks,
        task,
        &plan,
        server,
        &[("file", b_bytes), ("file", r_bytes)],
    )
    .await
    .try_into()
    .expect("two base objects");
    let entries = base_entries(
        &b_obj.object_id,
        b_bytes.len() as u64,
        &r_obj.object_id,
        r_bytes.len() as u64,
    );
    let uploaded = vec![b_obj.object_id, r_obj.object_id];
    write_and_commit(case, tasks, task, &plan, entries, vec![], uploaded, &[]).await
}

fn base_entries(b_id: &str, b_len: u64, r_id: &str, r_len: u64) -> Vec<CheckpointEntry> {
    let chunk = |id: &str| CheckpointContent::Chunked {
        objects: vec![id.to_owned()],
    };
    vec![
        file_entry(
            "base.txt",
            b_len,
            false,
            CheckpointTier::Required,
            chunk(b_id),
        ),
        CheckpointEntry::Directory {
            path: "dir/sub".to_owned(),
        },
        file_entry(
            "removed.txt",
            r_len,
            false,
            CheckpointTier::Required,
            chunk(r_id),
        ),
    ]
}

async fn commit_incremental(
    case: &Case,
    tasks: &DurableTasks,
    task: &DecisionDurableTaskVersion,
    server: &Server,
    base: &CheckpointPlan,
) -> (CheckpointPlan, [String; 3], String) {
    let (bundle, c1, c2, c3, hist) = (
        b"alpha-beta-payload",
        b"chunk-0001-",
        b"chunk-0002-",
        b"chunk-0003-end",
        b"private-transcript",
    );
    let logical = (12 + 15 + bundle.len() + c1.len() + c2.len() + c3.len()) as u64;
    let plan = plan_generation(
        case,
        tasks,
        task,
        CheckpointMode::Incremental,
        base.base_id.clone(),
        None,
        &[bundle, c1, c2, c3, hist],
        logical,
        9,
    )
    .await;
    let items: [(&str, &[u8]); 5] = [
        ("file", bundle),
        ("file", c1),
        ("file", c2),
        ("file", c3),
        ("history", hist),
    ];
    let [b_obj, o1, o2, o3, h_obj]: [CheckpointObject; 5] =
        seal_and_upload(case, tasks, task, &plan, server, &items)
            .await
            .try_into()
            .expect("five incremental objects");
    let chunks = [
        o1.object_id.clone(),
        o2.object_id.clone(),
        o3.object_id.clone(),
    ];
    let entries = incremental_entries(
        &b_obj.object_id,
        &chunks,
        (c1.len() + c2.len() + c3.len()) as u64,
    );
    let uploaded = vec![
        b_obj.object_id,
        o1.object_id,
        o2.object_id,
        o3.object_id,
        h_obj.object_id.clone(),
    ];
    let hist_meta = [(
        h_obj.object_id.as_str(),
        h_obj.plaintext.sha256.as_str(),
        h_obj.plaintext.size,
    )];
    let committed = write_and_commit(
        case,
        tasks,
        task,
        &plan,
        entries,
        vec![h_obj.object_id.clone()],
        uploaded,
        &hist_meta,
    )
    .await;
    (committed, chunks, h_obj.object_id)
}

fn incremental_entries(
    bundle_id: &str,
    chunks: &[String; 3],
    chunked_len: u64,
) -> Vec<CheckpointEntry> {
    let packed = |offset, length| CheckpointContent::Packed {
        bundle_object_id: bundle_id.to_owned(),
        offset,
        length,
    };
    vec![
        file_entry(
            "chunked.bin",
            chunked_len,
            false,
            CheckpointTier::Required,
            CheckpointContent::Chunked {
                objects: chunks.to_vec(),
            },
        ),
        file_entry(
            "empty.txt",
            0,
            false,
            CheckpointTier::Required,
            CheckpointContent::Chunked { objects: vec![] },
        ),
        CheckpointEntry::Directory {
            path: "out".to_owned(),
        },
        CheckpointEntry::Symlink {
            path: "out/latest".to_owned(),
            target: "../packed-b.txt".to_owned(),
        },
        file_entry(
            "packed-a.txt",
            6,
            false,
            CheckpointTier::Required,
            packed(0, 6),
        ),
        file_entry(
            "packed-b.txt",
            12,
            false,
            CheckpointTier::Required,
            packed(6, 12),
        ),
    ]
}

async fn commit_delta(
    case: &Case,
    tasks: &DurableTasks,
    task: &DecisionDurableTaskVersion,
    server: &Server,
    base: &CheckpointPlan,
    inc: &CheckpointPlan,
) -> CheckpointPlan {
    let delta_bytes = b"delta-override";
    let logical = (12 + 18 + 36 + delta_bytes.len()) as u64;
    let plan = plan_generation(
        case,
        tasks,
        task,
        CheckpointMode::Incremental,
        base.base_id.clone(),
        Some(inc.checkpoint_id.clone()),
        &[delta_bytes],
        logical,
        9,
    )
    .await;
    let kind = CheckpointTier::BuildCache.object_kind();
    let [delta_obj]: [CheckpointObject; 1] =
        seal_and_upload(case, tasks, task, &plan, server, &[(kind, delta_bytes)])
            .await
            .try_into()
            .expect("one delta object");
    let content = CheckpointContent::Chunked {
        objects: vec![delta_obj.object_id.clone()],
    };
    let entries = vec![
        file_entry(
            "delta.txt",
            delta_bytes.len() as u64,
            true,
            CheckpointTier::BuildCache,
            content,
        ),
        CheckpointEntry::Remove {
            path: "removed.txt".to_owned(),
        },
    ];
    write_and_commit(
        case,
        tasks,
        task,
        &plan,
        entries,
        vec![],
        vec![delta_obj.object_id],
        &[],
    )
    .await
}
