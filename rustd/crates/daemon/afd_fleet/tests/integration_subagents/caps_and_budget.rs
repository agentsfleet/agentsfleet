//! Depth/fan-out caps (`UZ-SUBAGENT-001`), recursive CTE `kill` racing a
//! concurrent depth-2 `spawn`, child model spend and heavy usage rolling into
//! the root durable task without cancelling the tree, and an exhausted payer
//! wallet emitting `Down::Cancel` to the parent and its active children.

use std::time::Duration;

use af_core::{error_code, etag::sha256_hex, id::Uuid7};
use af_crypto::entropy::Entropy;
use af_wire::decision::{DecisionQuestion, NamedQuestion, NoulCriteria};
use af_wire::subagent_verb::WorkspaceMode;
use afd_billing::Nanos;
use afd_bus::{Command, Received, Subject};
use afd_db::test_util::OwnedRows;
use afd_fleet::durable_task::{
    DurableTaskDependencies, DurableTaskLifecycle as _, DurableTaskRun, DurableTasks,
    PreparedDurableTask, PreparedPlan,
};
use afd_fleet::run::Standing;
use afd_fleet::run::write_fence::WriteFence;
use afd_fleet::subagent::{InvokeSubagent, MAX_OPEN_SUBAGENTS};
use afd_turns::Turns;
use serde_json::json;

use super::seed::{SeededTree, invoke_child, open_child_run, seed_tree};
use crate::support::Fixtures;

async fn verify_depth_cap(fixtures: &Fixtures, tree: &SeededTree) -> (Uuid7, Standing, WriteFence) {
    let parent_guard = tree.parent_guard();
    let d1 = invoke_child(
        fixtures,
        &tree.parent_standing,
        &parent_guard,
        "coder",
        "Depth 1",
        WorkspaceMode::Branch,
        tree.now,
    )
    .await;
    let (d1_run, d1_fence, d1_standing) = open_child_run(fixtures, tree, &d1.conversation_id).await;
    let d1_guard = WriteFence::new(tree.runner_id.clone(), d1_run, d1_fence);

    let d2 = invoke_child(
        fixtures,
        &d1_standing,
        &d1_guard,
        "research",
        "Depth 2",
        WorkspaceMode::Inherit,
        tree.now,
    )
    .await;
    let (d2_run, d2_fence, d2_standing) = open_child_run(fixtures, tree, &d2.conversation_id).await;
    let d2_guard = WriteFence::new(tree.runner_id.clone(), d2_run, d2_fence);

    let d3_err = fixtures
        .runs()
        .invoke_subagent(
            &d2_standing,
            InvokeSubagent {
                type_name: "research",
                role: "Depth 3",
                prompt: "Too deep",
                model: None,
                workspace: WorkspaceMode::Inherit,
            },
            &d2_guard,
            tree.now,
        )
        .await
        .expect_err("depth > 2 must refuse");
    assert_eq!(d3_err.code(), error_code::SUBAGENT_CAP_REACHED);
    (d1.conversation_id, d1_standing, d1_guard)
}

async fn verify_open_cap_and_kill_race(
    fixtures: &Fixtures,
    tree: &SeededTree,
    d1_id: &Uuid7,
    d1_standing: &Standing,
    d1_guard: &WriteFence,
) {
    let parent_guard = tree.parent_guard();
    for idx in 2..MAX_OPEN_SUBAGENTS {
        let role = format!("Worker {idx}");
        let _ = invoke_child(
            fixtures,
            &tree.parent_standing,
            &parent_guard,
            "research",
            &role,
            WorkspaceMode::Inherit,
            tree.now,
        )
        .await;
    }
    let cap_err = fixtures
        .runs()
        .invoke_subagent(
            &tree.parent_standing,
            InvokeSubagent {
                type_name: "research",
                role: "Overflow Worker",
                prompt: "Exceeds 8 open cap",
                model: None,
                workspace: WorkspaceMode::Inherit,
            },
            &parent_guard,
            tree.now,
        )
        .await
        .expect_err("9th open child must refuse");
    assert_eq!(cap_err.code(), error_code::SUBAGENT_CAP_REACHED);

    let (runs_a, runs_b) = (fixtures.runs(), fixtures.runs());
    let (kill_res, _spawn_res) = tokio::join!(
        runs_a.kill_subagents(
            &tree.parent_standing,
            std::slice::from_ref(d1_id),
            &parent_guard
        ),
        runs_b.invoke_subagent(
            d1_standing,
            InvokeSubagent {
                type_name: "research",
                role: "Raced Depth 2",
                prompt: "Must not orphan",
                model: None,
                workspace: WorkspaceMode::Inherit,
            },
            d1_guard,
            tree.now,
        ),
    );
    kill_res.expect("root kill succeeds");
    let open_in_subtree: i64 = sqlx::query_scalar(
        "WITH RECURSIVE sub AS ( \
            SELECT id, status FROM loops.threads WHERE id = $1 \
            UNION ALL \
            SELECT l.id, l.status FROM loops.threads l JOIN sub s ON l.parent_thread_id = s.id \
         ) SELECT count(*) FROM sub WHERE status <> 'cancelled'",
    )
    .bind(d1_id)
    .fetch_one(&mut *fixtures.database.acquire().await.expect("conn"))
    .await
    .expect("subtree check");
    assert_eq!(
        open_in_subtree, 0,
        "recursive kill racing depth-2 spawn leaves zero orphans"
    );
    fixtures
        .runs()
        .kill_all_subagents(&tree.parent_standing, &parent_guard)
        .await
        .expect("kill all");
}

pub(super) async fn bind_durable_task(fixtures: &Fixtures, tree: &SeededTree) -> (Uuid7, Standing) {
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
    let questions = vec![NamedQuestion {
        name: "done".to_owned(),
        question: DecisionQuestion::Noul {
            instructions: "Did the work complete?".to_owned(),
            criteria: NoulCriteria {
                yes: "Completed cleanly.".to_owned(),
                no: "Incomplete.".to_owned(),
            },
        },
    }];
    let goal = "Finish the work";
    let item = PreparedDurableTask::from_parts(
        "Spending Task".to_owned(),
        goal.to_owned(),
        questions,
        sha256_hex(goal.as_bytes()),
        json!({"kind": "api_only"}).to_string(),
    );
    let plan = PreparedPlan::from_parts(
        tree.parent_turn_id.clone(),
        sha256_hex(b"budget-plan"),
        vec![item],
    );
    let bound = tasks
        .bind(
            DurableTaskRun {
                runner_id: &tree.runner_id,
                run_id: &tree.parent_run_id,
                fencing_token: tree.parent_fence,
            },
            &plan,
        )
        .await
        .expect("bind durable task");
    let task_id = bound
        .items
        .first()
        .expect("bound item")
        .durable_task_id
        .clone()
        .expect("durable task id");
    assert!(
        tasks
            .attach_run(&tree.parent_run_id, &task_id, 1)
            .await
            .expect("attach run")
    );
    let mut conn = fixtures.database.acquire().await.expect("conn");
    sqlx::query(
        "UPDATE loops.threads SET active_run_id = $2, fencing_token = $3, status = 'running' \
          WHERE id = $1",
    )
    .bind(&task_id)
    .bind(&tree.parent_run_id)
    .bind(i64::try_from(tree.parent_fence).expect("fence"))
    .execute(&mut *conn)
    .await
    .expect("activate task lane");
    sqlx::query("UPDATE loops.runs SET thread_id = $2 WHERE id = $1")
        .bind(&tree.parent_run_id)
        .bind(&task_id)
        .execute(&mut *conn)
        .await
        .expect("repoint parent attempt");
    let standing = fixtures
        .plane()
        .standing(
            &tree.runner_id,
            tree.parent_run_id.clone(),
            tree.parent_fence,
        )
        .await
        .expect("task standing");
    (task_id, standing)
}

/// A thousand dollars of child model spend: a task carries no model limit, so no figure stops it.
const HEAVY_SPEND_NANOS: i64 = 1_000_000_000_000;

async fn verify_child_spend_rolls_up_without_cancelling_tree(
    fixtures: &Fixtures,
    tree: &SeededTree,
) {
    let (task_id, task_standing) = bind_durable_task(fixtures, tree).await;
    let task_guard = tree.parent_guard();
    let child = invoke_child(
        fixtures,
        &task_standing,
        &task_guard,
        "research",
        "Spend Child",
        WorkspaceMode::Inherit,
        tree.now,
    )
    .await;
    let (child_run_id, _child_fence, _child_standing) =
        open_child_run(fixtures, tree, &child.conversation_id).await;

    let mut conn = fixtures.database.acquire().await.expect("conn");
    fixtures
        .runs()
        .rollup_durable_task_nanos(&mut conn, &task_id, Nanos::from_i64(HEAVY_SPEND_NANOS))
        .await
        .expect("roll up child spend");
    let (used, status, ended): (i64, String, bool) = sqlx::query_as(
        "SELECT used_model_nanos, status, terminal_at IS NOT NULL FROM fleet.durable_tasks WHERE id = $1",
    )
    .bind(&task_id)
    .fetch_one(&mut *conn)
    .await
    .expect("task row");
    assert_eq!(used, HEAVY_SPEND_NANOS, "child spend counts as task usage");
    assert!(!ended, "spend alone never ends the task (status {status})");
    let attempts: Vec<String> =
        sqlx::query_scalar("SELECT status FROM loops.runs WHERE id = ANY($1)")
            .bind([tree.parent_run_id.clone(), child_run_id.clone()])
            .fetch_all(&mut *conn)
            .await
            .expect("attempt statuses");
    assert_eq!(attempts.len(), 2, "parent and child attempts exist");
    assert!(
        attempts
            .iter()
            .all(|status| status != af_core::turn::status::CANCELLED),
        "spend never cancels the tree: {attempts:?}"
    );
    drop(conn);
    verify_wallet_exhaustion_cancels_tree(fixtures, tree, &task_id, &child_run_id).await;
}

/// A thousand running hours and ten thousand runs, publications and decision
/// calls leave the parent's run renewing; once the payer has no wallet to
/// fund another slice, the next usage report on the parent's run is refused
/// and cancels the whole tree: `Down::Cancel` reaches the parent and the
/// active child.
async fn verify_wallet_exhaustion_cancels_tree(
    fixtures: &Fixtures,
    tree: &SeededTree,
    task_id: &Uuid7,
    child_run_id: &Uuid7,
) {
    let mut conn = fixtures.database.acquire().await.expect("conn");
    sqlx::query(
        "UPDATE fleet.durable_tasks SET used_running_nanos = 3600000000000000, used_runs = 10000, \
         used_publications = 10000, used_decision_calls = 10000, \
         created_at = created_at - interval '365 days' WHERE id = $1",
    )
    .bind(task_id)
    .execute(&mut *conn)
    .await
    .expect("heavy usage on a year-old task");
    sqlx::query("DELETE FROM billing.wallets WHERE tenant_id = $1")
        .bind(&tree.tenant)
        .execute(&mut *conn)
        .await
        .expect("the payer has no wallet left");
    drop(conn);
    let mut sub = fixtures
        .bus()
        .subscribe(&Subject::RunnerCommand(tree.runner_id.clone()))
        .await
        .expect("subscribe runner commands");
    let refused = fixtures
        .plane()
        .record_usage_report(
            &tree.runner_id,
            &tree.parent_run_id,
            tree.parent_fence,
            &[],
            tree.now,
        )
        .await
        .expect_err("a payer that cannot fund a slice loses the run");
    assert_eq!(refused.code(), error_code::RUN_RENEWAL_NO_CREDITS);

    let mut cancelled_runs = Vec::new();
    for _ in 0..2 {
        let received = tokio::time::timeout(Duration::from_secs(5), sub.recv())
            .await
            .expect("Down::Cancel arrives within 5s")
            .expect("command frame");
        if let Received::Message(msg) = received
            && let Ok(Command::Cancel { run_id }) = serde_json::from_str::<Command>(&msg.payload)
        {
            cancelled_runs.push(run_id);
        }
    }
    assert!(
        cancelled_runs.contains(&tree.parent_run_id),
        "{cancelled_runs:?}"
    );
    assert!(cancelled_runs.contains(child_run_id), "{cancelled_runs:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_subagent_caps_recursive_kill_race_spend_rollup_and_wallet_exhaustion_cancel() {
    let fixtures = Fixtures::create().await;
    let mut cleanup = OwnedRows::new(&fixtures.shared_lane());
    let tree = seed_tree(&fixtures, &mut cleanup).await;

    let (d1_id, d1_standing, d1_guard) = verify_depth_cap(&fixtures, &tree).await;
    verify_open_cap_and_kill_race(&fixtures, &tree, &d1_id, &d1_standing, &d1_guard).await;
    verify_child_spend_rolls_up_without_cancelling_tree(&fixtures, &tree).await;

    cleanup.finish().await.expect("cleanup");
}
