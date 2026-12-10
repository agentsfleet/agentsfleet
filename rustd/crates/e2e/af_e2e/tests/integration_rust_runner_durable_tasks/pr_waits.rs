//! Waits on the task that fixes its pull request, each printing what the
//! scenario holds when it runs out, and the publications it confirmed.
#![cfg_attr(
    not(target_os = "linux"),
    expect(
        dead_code,
        reason = "KVM entry points run on Linux; helpers stay typechecked on every host"
    )
)]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;
use af_wire::durable_task::{DurableTaskEffectState, DurableTaskState};
use afd_fleet::test_util::github::Server;

use super::wait::{DEADLINE, POLL};
use crate::e2e::Scenario;

/// What the scenario holds about `task` when a wait on it runs out, so the
/// failure names its cause: the task row, its runs, its turns and the stop
/// reports the chat was handed (each with its status and failure), its
/// publications, and every request the GitHub stand-in saw.
pub(super) async fn evidence(scene: &Scenario, task: &Uuid7, github: &Server) -> String {
    let mut conn = scene.booted.database.acquire().await.expect("connection");
    let rows: String = sqlx::query_scalar(
        "SELECT jsonb_pretty(jsonb_build_object( \
         'task', (SELECT jsonb_build_object('status', status, 'generation', generation, \
         'stop_generation', stop_generation, 'head', target->>'head', \
         'input_sequence', input_sequence, \
         'covered_input_sequence', covered_input_sequence, \
         'effect_cursor', effect_cursor, \
         'confirmed_effect_watermark', confirmed_effect_watermark, \
         'checkpoint_id', checkpoint_id, 'wait_sequence', wait_sequence, \
         'wait_expected_head', wait_expected_head, \
         'wait_cancelled_at', wait_cancelled_at, 'used_runs', used_runs) \
         FROM fleet.durable_tasks WHERE id = $1), \
         'runs', (SELECT jsonb_agg(jsonb_build_object('id', id, 'runner_id', runner_id, \
         'status', status, 'generation', durable_task_generation, \
         'settled_at', settled_at) ORDER BY created_at) \
         FROM exec.attempts WHERE durable_task_id = $1), \
         'turns', (SELECT jsonb_agg(jsonb_build_object('id', id, 'actor', actor, \
         'status', status, 'failure_reason', failure_reason, \
         'failure_detail', failure_detail, 'answer_text', answer_text, \
         'request', request_json) ORDER BY sequence) \
         FROM ( \
           SELECT id, sequence, actor, status, NULL::text AS failure_reason, \
                  NULL::text AS failure_detail, NULL::text AS answer_text, request_json \
           FROM exec.inbox WHERE durable_task_id = $1 OR actor = $2 \
           UNION ALL \
           SELECT id, sequence, actor, status, failure_reason, failure_detail, \
                  answer_text, request_json \
           FROM exec.messages WHERE durable_task_id = $1 OR actor = $2 \
         ) t), \
         'effects', (SELECT jsonb_agg(jsonb_build_object('ordinal', ordinal, \
         'status', status, 'expected_head', expected_head, \
         'tested_tree', tested_tree, 'commit_oid', commit_oid, \
         'runner_id', original_runner_id) ORDER BY ordinal) \
         FROM fleet.durable_task_effects WHERE durable_task_id = $1)))",
    )
    .bind(task)
    .bind(format!("durable_task_report:{task}"))
    .fetch_one(&mut *conn)
    .await
    .expect("read the task's evidence");
    format!("{rows}\n{}", github.evidence())
}

/// Waits until `task` is blocked with its wait armed on `head`.
pub(super) async fn wait_for_blocked_on(
    scene: &Scenario,
    task: &Uuid7,
    head: &str,
    github: &Server,
) {
    let deadline = tokio::time::Instant::now() + DEADLINE;
    let mut armed = false;
    while !armed && tokio::time::Instant::now() < deadline {
        let mut conn = scene.booted.database.acquire().await.expect("connection");
        armed = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM fleet.durable_tasks \
              WHERE id = $1 AND status = $2 AND wait_expected_head = $3 \
                AND wait_sequence IS NOT NULL AND wait_cancelled_at IS NULL)",
        )
        .bind(task)
        .bind(DurableTaskState::Blocked.as_str())
        .bind(head)
        .fetch_one(&mut *conn)
        .await
        .expect("read the task's wait");
        if !armed {
            tokio::time::sleep(POLL).await;
        }
    }
    let evidence = if armed {
        String::new()
    } else {
        evidence(scene, task, github).await
    };
    assert!(
        armed,
        "task {task} did not block waiting on {head}:\n{evidence}"
    );
}

/// Waits until the fleet's chat has settled every turn queued for it.
pub(super) async fn wait_for_chat_settled(scene: &Scenario, task: &Uuid7, github: &Server) {
    let deadline = tokio::time::Instant::now() + DEADLINE;
    let mut settled = false;
    while !settled && tokio::time::Instant::now() < deadline {
        let mut conn = scene.booted.database.acquire().await.expect("connection");
        settled = sqlx::query_scalar(
            "SELECT NOT EXISTS (SELECT 1 FROM exec.inbox \
              WHERE fleet_id = $1 AND durable_task_id IS NULL)",
        )
        .bind(&scene.fleet)
        .fetch_one(&mut *conn)
        .await
        .expect("read the chat's queue");
        if !settled {
            tokio::time::sleep(POLL).await;
        }
    }
    let evidence = if settled {
        String::new()
    } else {
        evidence(scene, task, github).await
    };
    assert!(
        settled,
        "the chat did not settle the task's stop report:\n{evidence}"
    );
}

/// Waits until `server` has answered every request scripted for it.
pub(super) async fn wait_for_drained(scene: &Scenario, task: &Uuid7, server: &Server) {
    let deadline = tokio::time::Instant::now() + DEADLINE;
    while server.pending() > 0 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(POLL).await;
    }
    let drained = server.pending() == 0;
    let evidence = if drained {
        String::new()
    } else {
        evidence(scene, task, server).await
    };
    assert!(
        drained,
        "a scripted GitHub request never arrived:\n{evidence}"
    );
}

/// Each confirmed publication of `task`, in order: the head it expected, the
/// tree it tested, the commit it made and the runner that made it.
pub(super) async fn confirmed(
    scene: &Scenario,
    task: &Uuid7,
) -> Vec<(String, String, String, Uuid7)> {
    let mut conn = scene.booted.database.acquire().await.expect("connection");
    sqlx::query_as(
        "SELECT expected_head, tested_tree, commit_oid, original_runner_id \
           FROM fleet.durable_task_effects \
          WHERE durable_task_id = $1 AND status = $2 ORDER BY ordinal",
    )
    .bind(task)
    .bind(DurableTaskEffectState::Confirmed.as_str())
    .fetch_all(&mut *conn)
    .await
    .expect("read the task's publications")
}
