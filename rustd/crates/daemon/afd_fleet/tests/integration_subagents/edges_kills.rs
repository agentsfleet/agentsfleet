//! Kill, orphan checkpoint GC, cancelled-lane refusal, and unreachable-bus
//! warning helpers for `integration_subagents::edges`.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::{error_code, id::Uuid7};
use af_crypto::entropy::Entropy;
use af_wire::subagent_verb::WorkspaceMode;
use afd_billing::Nanos;
use afd_db::test_util::mint_id;
use afd_fleet::run::Runs;
use afd_fleet::run::write_fence::WriteFence;
use afd_fleet::subagent::{
    InvokeSubagent, SendSubagentMessage, SettleNotice, SubagentBootFailure, SubagentReads,
};

use super::seed::SeededTree;
use crate::support::Fixtures;

pub(super) async fn verify_kills_orphan_gc_and_cancelled_refusals(
    fixtures: &Fixtures,
    tree: &SeededTree,
    guard: &WriteFence,
    stale_guard: &WriteFence,
    child_b: &Uuid7,
) {
    assert_eq!(
        fixtures
            .runs()
            .kill_subagents(
                &tree.parent_standing,
                std::slice::from_ref(child_b),
                stale_guard
            )
            .await
            .expect_err("stale kill")
            .code(),
        error_code::RUN_STALE_FENCING_TOKEN
    );
    assert_eq!(
        fixtures
            .runs()
            .kill_subagents(&tree.parent_standing, &[mint_id()], guard)
            .await
            .expect_err("unknown kill target")
            .code(),
        error_code::RUN_NOT_FOUND
    );
    assert_eq!(
        fixtures
            .runs()
            .kill_all_subagents(&tree.parent_standing, stale_guard)
            .await
            .expect_err("stale kill all")
            .code(),
        error_code::RUN_STALE_FENCING_TOKEN
    );

    sqlx::query("UPDATE loops.threads SET head_checkpoint_id = $2 WHERE id = $1")
        .bind(child_b)
        .bind(mint_id())
        .execute(&mut *fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("attach orphan checkpoint id");
    let offline_runs = Runs::new(
        fixtures.database.clone(),
        afd_bus::test_util::unreachable(),
        Entropy::new(),
    );
    offline_runs
        .kill_subagents(&tree.parent_standing, std::slice::from_ref(child_b), guard)
        .await
        .expect("kill child_b with orphan gc");

    assert_eq!(
        fixtures
            .runs()
            .send_subagent_message(
                &tree.parent_standing,
                SendSubagentMessage {
                    recipient_lane_id: child_b,
                    message: "too late",
                },
                guard,
                tree.now,
            )
            .await
            .expect_err("cancelled recipient")
            .code(),
        error_code::RUN_CANCELLED
    );
    sqlx::query("UPDATE loops.threads SET status = $2 WHERE id = $1")
        .bind(&tree.fleet)
        .bind(af_core::lane::status::CANCELLED)
        .execute(&mut *fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("mark parent lane cancelled");
    assert_eq!(
        fixtures
            .runs()
            .invoke_subagent(
                &tree.parent_standing,
                InvokeSubagent {
                    type_name: "research",
                    role: "After Cancel",
                    prompt: "nope",
                    model: None,
                    workspace: WorkspaceMode::Inherit,
                },
                guard,
                tree.now,
            )
            .await
            .expect_err("cancelled parent cannot spawn")
            .code(),
        error_code::RUN_CANCELLED
    );
}

pub(super) async fn verify_ghost_rollup_and_reads(fixtures: &Fixtures, tree: &SeededTree) {
    let ghost = mint_id();
    let mut conn = fixtures.database.acquire().await.expect("conn");
    for lane in [&ghost, &tree.fleet] {
        let res = fixtures
            .runs()
            .rollup_subagent_settle(
                &mut conn,
                SettleNotice {
                    child_lane_id: lane,
                    status: "completed",
                    message: "noop",
                    share_overlay: None,
                    model_nanos: Nanos::ZERO,
                    now: tree.now,
                },
            )
            .await
            .expect("noop rollup");
        assert!(res.wake_parent.is_none());
    }
    drop(conn);
    assert_eq!(
        fixtures
            .runs()
            .report_subagent_boot_failure(SubagentBootFailure {
                child_lane_id: &ghost,
                detail: "gone",
                now: tree.now,
            })
            .await
            .expect_err("ghost boot failure")
            .code(),
        error_code::RUN_NOT_FOUND
    );
    let reads = SubagentReads::new(fixtures.database.clone());
    assert_eq!(
        reads
            .list_fleet_subagents(&tree.workspace, &tree.fleet)
            .await
            .expect("reads list")
            .len(),
        2
    );
}
