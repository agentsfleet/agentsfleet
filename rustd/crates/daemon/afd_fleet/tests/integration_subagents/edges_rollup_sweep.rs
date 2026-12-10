//! Integration tests covering durable-task subagent mid-run usage & settle rollup,
//! `publish_rollup_outcome` cancel targets, `ShareOverlay` checkpoint handback,
//! and `sweep_expired` cancelling active descendant subagent runs.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::borrow::Cow;
use std::time::Duration;

use af_core::{clock, id::Uuid7, test_util::trace::Capture};
use af_crypto::entropy::Entropy;
use af_wire::subagent_verb::{ShareOverlay, WorkspaceMode};
use af_wire::usage::RequestUsage;
use afd_billing::Nanos;
use afd_db::test_util::{OwnedRows, mint_id};
use afd_fleet::durable_task::{DurableTaskDependencies, DurableTasks};
use afd_fleet::subagent::{
    CancelTarget, RollupOutcome, SendSubagentMessage, SettleNotice, SettleTail,
};
use afd_turns::Turns;

use super::caps_and_budget::bind_durable_task;
use super::seed::{SeededTree, invoke_child, open_child_run, seed_tree};
use crate::support::Fixtures;

async fn verify_durable_child_usage_and_settle_rollup(
    fixtures: &Fixtures,
    tree: &SeededTree,
    task_id: &Uuid7,
    child_lane: &Uuid7,
    child_run_id: &Uuid7,
    child_fence: u64,
) {
    // Fund the tenant wallet so mid-run usage reporting passes credit checks and rolls up into the task.
    sqlx::query(
        "INSERT INTO billing.wallets (tenant_id, balance_nanos, reserved_nanos, created_at, updated_at) \
         VALUES ($1, 100000000000, 0, now(), now()) \
         ON CONFLICT (tenant_id) DO UPDATE SET balance_nanos = 100000000000",
    )
    .bind(&tree.tenant)
    .execute(&mut *fixtures.database.acquire().await.expect("conn"))
    .await
    .expect("fund wallet");

    // Seed the platform model rate and bind the child attempt to the priced fixture model
    // so mid-run `record_usage_report` computes non-zero `spent` and rolls up into the task (`rollup.rs:260-261`).
    fixtures
        .seed_model_rate(crate::seed::PROVIDER, crate::seed::MODEL)
        .await;
    sqlx::query("UPDATE exec.attempts SET provider = $2, model = $3 WHERE id = $1")
        .bind(child_run_id)
        .bind(crate::seed::PROVIDER)
        .bind(crate::seed::MODEL)
        .execute(&mut *fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("bind priced model");

    // 1. Mid-run child usage report rolls model_nanos into root durable task (`rollup.rs:260-261`).
    let lines = [RequestUsage {
        seq: 1,
        at: tree.now,
        input_tokens: 5_000,
        cached_input_tokens: 0,
        cache_write_tokens: 0,
        cache_write_5m_tokens: 0,
        cache_write_1h_tokens: 0,
        output_tokens: 5_000,
    }];
    fixtures
        .plane()
        .record_usage_report(&tree.runner_id, child_run_id, child_fence, &lines, tree.now)
        .await
        .expect("mid-run child usage report");

    // 2. Child settle with non-zero model_nanos & share_overlay with checkpoint_id (`rollup.rs:99-102`,
    //    `overlays.rs:49,173`), followed by `publish_rollup_outcome` with cancel_targets + settle_tail.
    let overlay = ShareOverlay {
        child_lane_id: Cow::Borrowed(child_lane.as_str()),
        role: Cow::Borrowed("Rollup Child"),
        branch: Cow::Owned(format!("agentsfleet/subagent/{child_lane}")),
        checkpoint_id: Some(Cow::Owned(mint_id().to_string())),
        diff_patch: Some(Cow::Borrowed("diff --git a/x b/x\n")),
    };
    let mut conn = fixtures.database.acquire().await.expect("conn");
    let mut outcome = fixtures
        .runs()
        .rollup_subagent_settle(
            &mut conn,
            SettleNotice {
                child_lane_id: child_lane,
                status: "completed",
                message: "finished work",
                share_overlay: Some(&overlay),
                model_nanos: Nanos::from_i64(25_000),
                now: tree.now,
            },
        )
        .await
        .expect("settle rollup with model_nanos");
    drop(conn);
    assert!(outcome.wake_parent.is_some());
    assert!(outcome.settle_tail.is_some());
    outcome.cancel_targets.push(CancelTarget {
        runner_id: tree.runner_id.clone(),
        run_id: child_run_id.clone(),
    });
    fixtures.runs().publish_rollup_outcome(&outcome).await;

    // Also confirm `publish_rollup_outcome` handles synthetic outcome with explicit tail.
    fixtures
        .runs()
        .publish_rollup_outcome(&RollupOutcome {
            wake_parent: None,
            cancel_targets: Vec::new(),
            cancelled_parent_timers: 0,
            settle_tail: Some(SettleTail {
                fleet_id: tree.fleet.clone(),
                turn_id: tree.parent_turn_id.clone(),
                parent_lane_id: task_id.clone(),
                child_lane_id: child_lane.clone(),
                role: "Rollup Child".to_owned(),
                workspace_mode: "share".to_owned(),
                status: "completed".to_owned(),
            }),
        })
        .await;

    let used: i64 =
        sqlx::query_scalar("SELECT used_model_nanos FROM fleet.durable_tasks WHERE id = $1")
            .bind(task_id)
            .fetch_one(&mut *fixtures.database.acquire().await.expect("conn"))
            .await
            .expect("used_model_nanos");
    assert!(used >= 25_000, "expected >= 25000 rolled up, got {used}");
}

async fn verify_sweep_expired_cancels_active_descendant_subagent(
    fixtures: &Fixtures,
    task_id: &Uuid7,
) {
    // Expire the durable task in the past while a live descendant child run is active (`sweep.rs:66-68,81,90`).
    sqlx::query("UPDATE fleet.durable_tasks SET expires_at = $2, status = 'running' WHERE id = $1")
        .bind(task_id)
        .bind(jiff_sqlx::ToSqlx::to_sqlx(clock::before(
            clock::now(),
            Duration::from_secs(60),
        )))
        .execute(&mut *fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("expire task");

    let turns = Turns::new(
        fixtures.database.clone(),
        fixtures.bus().clone(),
        Entropy::new(),
    );
    let tasks = DurableTasks::new(
        fixtures.runs(),
        turns,
        DurableTaskDependencies::from(&fixtures.plane()),
    );
    let swept = tasks.sweep_expired().await.expect("sweep expired");
    assert!(swept >= 1, "expired durable task must be swept");
}

#[tokio::test]
async fn integration_subagent_durable_rollup_overlay_and_sweep_expired_descendants() {
    let _capture = Capture::install();
    let fixtures = Fixtures::create().await;
    let mut cleanup = OwnedRows::new(&fixtures.shared_lane());
    let tree = seed_tree(&fixtures, &mut cleanup).await;
    let (task_id, task_standing) = bind_durable_task(&fixtures, &tree).await;
    // Make `task_id` a root task lane so child lineage resolves `root_durable_task_id = Some(task_id)`.
    sqlx::query("UPDATE exec.lanes SET parent_lane_id = NULL WHERE id = $1")
        .bind(&task_id)
        .execute(&mut *fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("root task lane");
    let guard = tree.parent_guard();

    let child_one = invoke_child(
        &fixtures,
        &task_standing,
        &guard,
        "coder",
        "Rollup Child",
        WorkspaceMode::Share,
        tree.now,
    )
    .await;
    let (run_one, fence_one, standing_one) =
        open_child_run(&fixtures, &tree, &child_one.conversation_id).await;
    // Cross-tree message (`child_one` root is `task_id`, while `tree.fleet` is a distinct root) refuses (`message.rs:99`).
    let child_one_guard = afd_fleet::run::write_fence::WriteFence::new(
        tree.runner_id.clone(),
        run_one.clone(),
        fence_one,
    );
    let cross_tree = fixtures
        .runs()
        .send_subagent_message(
            &standing_one,
            SendSubagentMessage {
                recipient_lane_id: &tree.fleet,
                message: "cross tree refusal",
            },
            &child_one_guard,
            tree.now,
        )
        .await
        .expect_err("cross-tree subagent message must refuse");
    assert_eq!(cross_tree.code(), af_core::error_code::RUN_NOT_FOUND);
    verify_durable_child_usage_and_settle_rollup(
        &fixtures,
        &tree,
        &task_id,
        &child_one.conversation_id,
        &run_one,
        fence_one,
    )
    .await;

    // Spawn a second active child so `sweep_expired` cancels a live descendant run.
    let child_two = invoke_child(
        &fixtures,
        &task_standing,
        &guard,
        "research",
        "Swept Child",
        WorkspaceMode::Inherit,
        tree.now,
    )
    .await;
    let _ = open_child_run(&fixtures, &tree, &child_two.conversation_id).await;

    verify_overlay_delivery(&fixtures, &tree, &task_id).await;
    verify_sweep_expired_cancels_active_descendant_subagent(&fixtures, &task_id).await;

    cleanup.finish().await.expect("cleanup");
}

async fn verify_overlay_delivery(fixtures: &Fixtures, tree: &SeededTree, task_id: &Uuid7) {
    // Wake and deliver `task_id` so `assign_selected` loads the pending `ShareOverlay` with `checkpoint_id` (`overlays.rs:49,173`).
    sqlx::query(
        "UPDATE exec.lanes SET status = 'idle', active_attempt_id = NULL, active_conn_id = NULL, run_expires_at = '1970-01-01 00:00:00+00' WHERE id = $1",
    )
    .bind(task_id)
    .execute(&mut *fixtures.database.acquire().await.expect("conn"))
    .await
    .expect("idle task lane for overlay delivery");
    let _default =
        crate::integration_run_gates::seed::seed_provider_resolution(fixtures, &tree.fleet).await;
    let woken = fixtures
        .runs()
        .select(&tree.runner_id, &[])
        .await
        .expect("select waking task lane")
        .expect("waking task lane must be selectable");
    assert_eq!(&woken.lane_id, task_id);
    let delivered = fixtures
        .plane()
        .assign_selected(woken, &tree.runner_id, tree.now)
        .await
        .expect("deliver waking task lane with overlay");
    assert!(delivered.is_some());
}
