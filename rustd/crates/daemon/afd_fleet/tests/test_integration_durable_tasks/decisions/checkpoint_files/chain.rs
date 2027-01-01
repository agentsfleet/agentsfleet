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

#[derive(Clone, Copy)]
struct ChainCtx<'a> {
    case: &'a Case,
    tasks: &'a DurableTasks,
    task: &'a DecisionDurableTaskVersion,
    server: &'a Server,
}

impl ChainCtx<'_> {
    async fn plan(
        self,
        mode: CheckpointMode,
        base_id: Option<String>,
        parent_id: Option<String>,
        objects: &[&[u8]],
        logical: u64,
        entries: u32,
    ) -> CheckpointPlan {
        plan_generation(
            self.case, self.tasks, self.task, mode, base_id, parent_id, objects, logical, entries,
        )
        .await
    }

    async fn upload<const N: usize>(
        self,
        plan: &CheckpointPlan,
        items: &[(&str, &[u8]); N],
    ) -> [CheckpointObject; N] {
        seal_and_upload(self.case, self.tasks, self.task, plan, self.server, items)
            .await
            .try_into()
            .expect("uploaded objects count")
    }

    async fn commit(
        self,
        plan: &CheckpointPlan,
        entries: Vec<CheckpointEntry>,
        history_ids: Vec<String>,
        uploaded: Vec<String>,
        history_meta: &[(&str, &str, u64)],
    ) -> CheckpointPlan {
        write_and_commit(
            self.case,
            self.tasks,
            self.task,
            plan,
            entries,
            history_ids,
            uploaded,
            history_meta,
        )
        .await
    }
}

pub(super) async fn seed_three_generation_chain(
    case: &Case,
    tasks: &DurableTasks,
    task: &DecisionDurableTaskVersion,
    server: &Server,
) -> SeededChain {
    let ctx = ChainCtx {
        case,
        tasks,
        task,
        server,
    };
    let base = commit_base(ctx).await;
    let (inc, chunk_ids, history_id) = commit_incremental(ctx, &base).await;
    let _delta = commit_delta(ctx, &base, &inc).await;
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
    let ctx = ChainCtx {
        case,
        tasks,
        task,
        server,
    };
    let base_plan = ctx
        .plan(CheckpointMode::RetainBase, None, None, &[], 0, 0)
        .await;
    let base = ctx.commit(&base_plan, vec![], vec![], vec![], &[]).await;
    let size = bytes.len() as u64;
    let plan = ctx
        .plan(
            CheckpointMode::Incremental,
            base.base_id,
            None,
            &[bytes],
            size,
            1,
        )
        .await;
    let [obj] = ctx.upload(&plan, &[("file", bytes)]).await;
    let content = CheckpointContent::Chunked {
        objects: vec![obj.object_id.clone()],
    };
    let entry = file_entry(path, size, false, CheckpointTier::Required, content);
    let committed = ctx
        .commit(&plan, vec![entry], vec![], vec![obj.object_id.clone()], &[])
        .await;
    (committed, obj)
}

async fn commit_base(ctx: ChainCtx<'_>) -> CheckpointPlan {
    let (b_bytes, r_bytes) = (b"base-content", b"will-be-removed");
    let logical = (b_bytes.len() + r_bytes.len()) as u64;
    let plan = ctx
        .plan(
            CheckpointMode::RetainBase,
            None,
            None,
            &[b_bytes, r_bytes],
            logical,
            3,
        )
        .await;
    let [b_obj, r_obj] = ctx
        .upload(&plan, &[("file", b_bytes), ("file", r_bytes)])
        .await;
    let entries = base_entries(
        &b_obj.object_id,
        b_bytes.len() as u64,
        &r_obj.object_id,
        r_bytes.len() as u64,
    );
    let uploaded = vec![b_obj.object_id, r_obj.object_id];
    ctx.commit(&plan, entries, vec![], uploaded, &[]).await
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

const INC_ITEMS: [(&str, &[u8]); 5] = [
    ("file", b"alpha-beta-payload"),
    ("file", b"chunk-0001-"),
    ("file", b"chunk-0002-"),
    ("file", b"chunk-0003-end"),
    ("history", b"private-transcript"),
];

async fn commit_incremental(
    ctx: ChainCtx<'_>,
    base: &CheckpointPlan,
) -> (CheckpointPlan, [String; 3], String) {
    let payloads: [&[u8]; 5] = INC_ITEMS.map(|(_, bytes)| bytes);
    let chunked_len = (payloads[1].len() + payloads[2].len() + payloads[3].len()) as u64;
    let logical = 27 + payloads[0].len() as u64 + chunked_len;
    let plan = ctx
        .plan(
            CheckpointMode::Incremental,
            base.base_id.clone(),
            None,
            &payloads,
            logical,
            9,
        )
        .await;
    let [b_obj, o1, o2, o3, h_obj] = ctx.upload(&plan, &INC_ITEMS).await;
    let chunks = [
        o1.object_id.clone(),
        o2.object_id.clone(),
        o3.object_id.clone(),
    ];
    let entries = incremental_entries(&b_obj.object_id, &chunks, chunked_len);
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
    let committed = ctx
        .commit(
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
    ctx: ChainCtx<'_>,
    base: &CheckpointPlan,
    inc: &CheckpointPlan,
) -> CheckpointPlan {
    let delta_bytes = b"delta-override";
    let logical = (12 + 18 + 36 + delta_bytes.len()) as u64;
    let plan = ctx
        .plan(
            CheckpointMode::Incremental,
            base.base_id.clone(),
            Some(inc.checkpoint_id.clone()),
            &[delta_bytes],
            logical,
            9,
        )
        .await;
    let kind = CheckpointTier::BuildCache.object_kind();
    let [delta_obj] = ctx.upload(&plan, &[(kind, delta_bytes.as_slice())]).await;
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
    ctx.commit(&plan, entries, vec![], vec![delta_obj.object_id], &[])
        .await
}
