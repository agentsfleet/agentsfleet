//! End-to-end checkpoint workspace file listing, pagination, verified streaming
//! decryption, and refusal checks over live Postgres and a TLS object fixture.
#![expect(
    clippy::expect_used,
    reason = "integration tests assert checkpoint file behavior loudly"
)]

mod chain;
mod faults;
mod upload;

use af_core::{error_code, id::Uuid7};
use af_wire::durable_task::{CheckpointTier, DurableTaskFileEntry};
use afd_fleet::durable_task::{CheckpointFileCaller, DurableTaskLifecycle as _, DurableTasks};

use super::{
    super::fixture::{Case, exercise, id},
    checkpoint_remote::configured,
    checkpoint_server::Server,
    fixture::Decisions,
};
use chain::{SeededChain, seed_three_generation_chain};
use faults::{fault_cases, verify_refusals, verify_storage_faults};
use upload::read_all;

#[tokio::test]
async fn checkpoint_files_list_and_stream_across_base_incremental_and_delta_chain() {
    exercise(list_and_stream).await;
}

#[tokio::test]
async fn checkpoint_files_refuse_tombstoned_corrupt_and_rotated_key_checkpoints() {
    exercise(fault_cases).await;
}

async fn list_and_stream(case: &Case) {
    let server = Server::start().await;
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let task_id = id(&task.durable_task_id);
    let tasks = configured(&fixture, &server).await;

    verify_before_commit(case, &tasks, &task_id).await;
    let seeded = seed_three_generation_chain(case, &tasks, &task, &server).await;
    verify_paginated_listing(case, &tasks, &task_id, &seeded).await;
    verify_packed_and_base_reads(case, &tasks, &task_id).await;
    verify_chunked_and_delta_reads(case, &tasks, &task_id).await;
    verify_refusals(case, &tasks, &task_id).await;
    verify_storage_faults(case, &tasks, &task_id, &server, &seeded).await;

    fixture.model.finish().await.expect("model cleanup");
    server.finish().await;
}

async fn verify_before_commit(case: &Case, tasks: &DurableTasks, task_id: &Uuid7) {
    let scope = CheckpointFileCaller::Scope(&case.scope);
    let run = CheckpointFileCaller::Run(case.run());
    let scope_empty = tasks
        .list_checkpoint_files(scope, task_id, None, 50)
        .await
        .expect("before-commit scope list");
    assert_eq!(scope_empty.items.len(), 0);
    assert_eq!(scope_empty.total, None);
    assert_eq!(scope_empty.next_cursor, None);

    let run_empty = tasks
        .list_checkpoint_files(run, task_id, None, 50)
        .await
        .expect("before-commit run list");
    assert_eq!(run_empty.total, None);

    for caller in [scope, run] {
        assert_eq!(
            tasks
                .open_checkpoint_file(caller, task_id, "base.txt")
                .await
                .expect_err("open before commit")
                .code(),
            error_code::DURABLE_TASK_NOT_FOUND
        );
    }
}

async fn verify_paginated_listing(
    case: &Case,
    tasks: &DurableTasks,
    task_id: &Uuid7,
    seeded: &SeededChain,
) {
    let scope_entries =
        collect_pages(tasks, CheckpointFileCaller::Scope(&case.scope), task_id).await;
    let run_entries = collect_pages(tasks, CheckpointFileCaller::Run(case.run()), task_id).await;
    assert_eq!(scope_entries, run_entries);
    let paths: Vec<&str> = scope_entries
        .iter()
        .map(DurableTaskFileEntry::path)
        .collect();
    assert_eq!(
        paths,
        vec![
            "base.txt",
            "chunked.bin",
            "delta.txt",
            "dir/sub",
            "empty.txt",
            "out",
            "out/latest",
            "packed-a.txt",
            "packed-b.txt",
        ]
    );
    assert!(!paths.contains(&"removed.txt"));
    assert!(!paths.iter().any(|p| p.contains(&seeded.history_id)));
    assert_tagged_variants(&scope_entries);
}

fn assert_tagged_variants(entries: &[DurableTaskFileEntry]) {
    assert_eq!(
        entries.get(2),
        Some(&DurableTaskFileEntry::File {
            path: "delta.txt".to_owned(),
            size_bytes: 14,
            executable: true,
            tier: CheckpointTier::BuildCache,
        })
    );
    assert_eq!(
        entries.get(5),
        Some(&DurableTaskFileEntry::Directory {
            path: "out".to_owned(),
        })
    );
    assert_eq!(
        entries.get(6),
        Some(&DurableTaskFileEntry::Symlink {
            path: "out/latest".to_owned(),
            target: "../packed-b.txt".to_owned(),
        })
    );
}

async fn collect_pages(
    tasks: &DurableTasks,
    caller: CheckpointFileCaller<'_>,
    task_id: &Uuid7,
) -> Vec<DurableTaskFileEntry> {
    let mut cursor: Option<String> = None;
    let mut all = Vec::new();
    let mut pages = 0_usize;
    loop {
        let page = tasks
            .list_checkpoint_files(caller, task_id, cursor.as_deref(), 2)
            .await
            .expect("page");
        assert_eq!(page.total, Some(9));
        assert!(page.items.len() <= 2);
        all.extend(page.items);
        pages += 1;
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(pages, 5);
    all
}

async fn verify_packed_and_base_reads(case: &Case, tasks: &DurableTasks, task_id: &Uuid7) {
    let scope = CheckpointFileCaller::Scope(&case.scope);
    let reader = tasks
        .open_checkpoint_file(scope, task_id, "base.txt")
        .await
        .expect("open base.txt");
    assert!(format!("{reader:?}").contains("base.txt"));
    assert_eq!(
        read_all(reader, 0, 12).await.expect("base"),
        b"base-content"
    );

    let packed_a = tasks
        .open_checkpoint_file(scope, task_id, "packed-a.txt")
        .await
        .expect("open packed-a");
    assert_eq!(read_all(packed_a, 1, 5).await.expect("packed-a"), b"lpha");

    let packed_b = tasks
        .open_checkpoint_file(scope, task_id, "packed-b.txt")
        .await
        .expect("open packed-b");
    assert_eq!(
        read_all(packed_b, 0, 12).await.expect("packed-b"),
        b"beta-payload"
    );
}

async fn verify_chunked_and_delta_reads(case: &Case, tasks: &DurableTasks, task_id: &Uuid7) {
    let scope = CheckpointFileCaller::Scope(&case.scope);
    let full = tasks
        .open_checkpoint_file(scope, task_id, "chunked.bin")
        .await
        .expect("open chunked");
    assert_eq!(
        read_all(full, 0, 36).await.expect("full chunked"),
        b"chunk-0001-chunk-0002-chunk-0003-end"
    );
    let span = tasks
        .open_checkpoint_file(scope, task_id, "chunked.bin")
        .await
        .expect("open chunked span");
    assert_eq!(
        read_all(span, 8, 25).await.expect("span"),
        b"01-chunk-0002-chu"
    );
    let run_mid = tasks
        .open_checkpoint_file(
            CheckpointFileCaller::Run(case.run()),
            task_id,
            "chunked.bin",
        )
        .await
        .expect("run open chunked");
    assert_eq!(
        read_all(run_mid, 11, 22).await.expect("mid chunk"),
        b"chunk-0002-"
    );

    let empty = tasks
        .open_checkpoint_file(scope, task_id, "empty.txt")
        .await
        .expect("open empty");
    assert_eq!(read_all(empty, 0, 0).await.expect("empty").len(), 0);

    let delta = tasks
        .open_checkpoint_file(scope, task_id, "delta.txt")
        .await
        .expect("open delta");
    assert_eq!(
        read_all(delta, 0, 14).await.expect("delta"),
        b"delta-override"
    );
}
