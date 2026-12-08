//! Daemon liveness sweeps, expired-work filtering, head-refresh backoff,
//! immediate pause/cancel `Command::Cancel`, and lapsed-run billing (`M266_001` §4).
#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "integration test fails loudly on unmet setup preconditions"
)]

use std::time::Duration;

use af_core::clock;
use af_wire::durable_task::DurableTaskState;
use af_wire::runner::{NetworkPolicy, SandboxTier};
use afd_api_wire::admin::RunnerAdminAction;
use afd_api_wire::approval::GateStatus;
use afd_approval::{Filter, Inbox};
use afd_bus::{Command, Received, Subject};
use afd_cron::timer::claim::claim_batch;
use afd_db::test_util::mint_id;
use afd_fleet::durable_task::{
    DurableTaskControl, DurableTaskLifecycle as _, DurableTaskReportOwner as _,
    HEAD_REFRESH_MAX_RETRIES, HeadRefresh, HeadRefreshRetryOutcome, head_refresh_retry_delay,
};
use afd_fleet::run::waiting::waiting;
use afd_fleet::test_util::github::Server;
use afd_gate::policy::approved::Approved;
use jiff_sqlx::ToSqlx as _;
use serde_json::json;

use super::{
    super::{
        super::fixture::{Case, exercise, id},
        fixture::Decisions,
        github_authority,
    },
    fixture::bind_shared_pr_tasks,
};
use crate::requests::enrolment;
use crate::seed::{MODEL, POSTURE, PROVIDER};

/// Dimension 4.2 — expired durable tasks and approval gates sweep cleanly,
/// `select_waiting_work` skips expired tasks, and revoked runners whose runs
/// lapsed delete cleanly (HTTP 204 equivalent) once billed (`M266_001` §4).
#[tokio::test]
async fn integration_expired_tasks_approval_gates_and_runner_delete() {
    exercise(async |case| Box::pin(verify_sweeps_and_runner_delete(case)).await).await;
}

async fn verify_sweeps_and_runner_delete(case: &Case) {
    let db = &case.held.fixtures.database;
    let fixture = Decisions::create(case).await;
    let bound = fixture.bind_goal().await;
    let task_id = id(&bound.durable_task_id);

    // 1. Settle the initial chat turn and expire the ready durable task's deadline.
    expire_task_and_verify_waiting_probe(case, &task_id).await;

    // 2. `sweep_expired` transitions the overdue durable task to `exhausted` and retires its turn.
    let swept_tasks = case
        .tasks
        .sweep_expired()
        .await
        .expect("expired task sweep");
    assert_eq!(swept_tasks, 1, "expired durable task swept once");
    assert_task_swept(db, &task_id).await;

    // 3. Seed an overdue approval gate and sweep it cleanly to `timed_out` with `resolved_at`.
    verify_approval_gate_sweep(case).await;

    // 4. Revoke a runner holding a lapsed active run; verify reaper meters & deletes cleanly.
    verify_lapsed_run_billing_and_runner_delete(case).await;

    fixture.model.finish().await.expect("model cleanup");
}

async fn expire_task_and_verify_waiting_probe(case: &Case, task_id: &af_core::id::Uuid7) {
    let mut conn = case.held.fixtures.database.acquire().await.expect("conn");
    sqlx::query(
        "WITH moved AS (DELETE FROM exec.inbox WHERE id = $1 RETURNING *) \
         INSERT INTO exec.messages \
           (id, sequence, lane_id, fleet_id, workspace_id, kind, actor, status, \
            producer, producer_key, payload_digest, request_json, reply_provider, reply_address, \
            resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at, \
            settled_at, durable_task_id, durable_task_generation, durable_task_activity, \
            durable_task_activity_sequence, opening_counted, created_at) \
         SELECT id, sequence, lane_id, fleet_id, workspace_id, kind, actor, status, \
                producer, producer_key, payload_digest, request_json, reply_provider, reply_address, \
                resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at, \
                now(), durable_task_id, durable_task_generation, durable_task_activity, \
                durable_task_activity_sequence, (opened_at IS NOT NULL), created_at \
         FROM moved",
    )
        .bind(&case.held.turn_id)
        .execute(&mut *conn)
        .await
        .expect("settle seed chat turn");
    sqlx::query(
        "UPDATE fleet.durable_tasks SET expires_at = now() - interval '10 seconds' WHERE id = $1",
    )
    .bind(task_id)
    .execute(&mut *conn)
    .await
    .expect("expire durable task");
    let probe = waiting(&mut conn, &[], true)
        .await
        .expect("waiting work probe");
    assert!(
        !probe.pending(),
        "expired durable task must not report pending work"
    );
}

async fn assert_task_swept(db: &afd_db::Db, task_id: &af_core::id::Uuid7) {
    let mut conn = db.acquire().await.expect("conn");
    let (status, terminal): (String, bool) = sqlx::query_as(
        "SELECT status, terminal_at IS NOT NULL FROM fleet.durable_tasks WHERE id = $1",
    )
    .bind(task_id)
    .fetch_one(&mut *conn)
    .await
    .expect("swept task row");
    assert_eq!(status, DurableTaskState::Exhausted.as_str());
    assert!(terminal, "swept task must stamp terminal_at");
    let unsettled_turns: i64 =
        sqlx::query_scalar("SELECT count(*) FROM exec.inbox WHERE durable_task_id = $1")
            .bind(task_id)
            .fetch_one(&mut *conn)
            .await
            .expect("count unsettled continuations");
    assert_eq!(unsettled_turns, 0, "expired task continuations retired");
}

async fn verify_approval_gate_sweep(case: &Case) {
    let db = &case.held.fixtures.database;
    let gate_id = mint_id();
    let action_id = mint_id();
    {
        let mut conn = db.acquire().await.expect("conn");
        sqlx::query(
            "INSERT INTO fleet.approval_gates \
             (id, fleet_id, workspace_id, action_id, tool_name, action_name, gate_type, \
              proposed_action, evidence, blast_radius, expires_at, status, detail, \
              connection_consent, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, 'shell', 'run', 'tool_action', 'echo hi', '{}'::jsonb, \
                     'workspace', now() - interval '10 seconds', 'pending', '', false, now(), now())",
        )
        .bind(&gate_id)
        .bind(&case.scope.fleet_id)
        .bind(&case.scope.workspace_id)
        .bind(&action_id)
        .execute(&mut *conn)
        .await
        .expect("seed expired approval gate")
    };
    let inbox = Inbox::new(
        db.clone(),
        case.held.fixtures.bus().clone(),
        case.turns.clone(),
    );
    let swept_gates = inbox.sweep_expired().await.expect("approval sweep");
    assert_eq!(swept_gates, 1, "overdue approval gate swept once");
    let (status, resolved): (String, bool) = {
        let mut conn = db.acquire().await.expect("conn");
        sqlx::query_as(
            "SELECT status, resolved_at IS NOT NULL FROM fleet.approval_gates WHERE id = $1",
        )
        .bind(&gate_id)
        .fetch_one(&mut *conn)
        .await
        .expect("swept gate row")
    };
    assert_eq!(status, GateStatus::TimedOut.as_str());
    assert!(resolved, "swept gate must stamp resolved_at");
    let timed_out_page = inbox
        .page(
            &case.scope.workspace_id,
            Filter {
                status: Some(GateStatus::TimedOut),
                fleet_id: Some(&case.scope.fleet_id),
                gate_type: None,
            },
            None,
            20,
        )
        .await
        .expect("read timed_out gate page");
    assert!(
        timed_out_page.iter().any(|row| row.gate_id == gate_id),
        "swept gate remains readable under TimedOut filter"
    );
}

async fn verify_lapsed_run_billing_and_runner_delete(case: &Case) {
    let db = &case.held.fixtures.database;
    let runners = case.held.fixtures.runners();
    let enrolled = runners
        .register(
            &enrolment(SandboxTier::Firecracker, NetworkPolicy::AllowAll, 1),
            "fixture:operator",
            case.held.now,
        )
        .await
        .expect("enrol runner to revoke");
    let lapsed_run = mint_id();
    let lapsed_turn = mint_id();
    let started = clock::after(case.held.now, Duration::from_secs(0));
    let expired_at = clock::after(started, Duration::from_secs(5));
    seed_lapsed_run(case, &enrolled.runner_id, &lapsed_turn, &lapsed_run).await;
    runners
        .platform()
        .transition(
            &enrolled.runner_id,
            RunnerAdminAction::Revoke,
            "fixture:operator",
            clock::after(expired_at, Duration::from_secs(1)),
        )
        .await
        .expect("revoke runner");

    let reaped_fleets = case
        .held
        .runs
        .reap_expired_runs(clock::now())
        .await
        .expect("reap expired runs");
    assert!(reaped_fleets.contains(&case.scope.fleet_id));
    assert_lapsed_run_billed(db, &lapsed_run).await;

    runners
        .platform()
        .delete_revoked(&enrolled.runner_id)
        .await
        .expect("revoked runner with billed lapsed run deletes cleanly");
}

async fn seed_lapsed_run(
    case: &Case,
    runner_id: &af_core::id::Uuid7,
    lapsed_turn: &af_core::id::Uuid7,
    lapsed_run: &af_core::id::Uuid7,
) {
    let mut conn = case.held.fixtures.database.acquire().await.expect("conn");
    let seq: i64 = sqlx::query_scalar(
        "SELECT COALESCE(GREATEST( \
             (SELECT max(sequence) FROM exec.inbox WHERE fleet_id = $1), \
             (SELECT max(sequence) FROM exec.messages WHERE fleet_id = $1) \
         ), 0) + 1",
    )
    .bind(&case.scope.fleet_id)
    .fetch_one(&mut *conn)
    .await
    .expect("next seq");
    sqlx::query(
        "INSERT INTO exec.inbox \
         (id, lane_id, fleet_id, workspace_id, sequence, actor, kind, request_json, status, \
          created_at, updated_at) \
         VALUES ($1, $2, $2, $3, $4, 'steer:fixture', 'chat', '{\"message\":\"lapsed\"}', \
                 'received', now() - interval '15 seconds', now())",
    )
    .bind(lapsed_turn)
    .bind(&case.scope.fleet_id)
    .bind(&case.scope.workspace_id)
    .bind(seq)
    .execute(&mut *conn)
    .await
    .expect("seed turn");
    sqlx::query(
        "INSERT INTO exec.attempts \
         (id, lane_id, runner_id, fleet_id, workspace_id, tenant_id, turn_id, turn_created_at, \
          posture, provider, model, last_metered_at, fencing_token, run_expires_at, \
          status, created_at, updated_at) \
         VALUES ($1, $3, $2, $3, $4, (SELECT tenant_id FROM fleet.fleets WHERE id = $3), \
                 $5, now() - interval '15 seconds', $6, $7, $8, \
                 now() - interval '15 seconds', 99, now() - interval '10 seconds', \
                 'active', now() - interval '15 seconds', now())",
    )
    .bind(lapsed_run)
    .bind(runner_id)
    .bind(&case.scope.fleet_id)
    .bind(&case.scope.workspace_id)
    .bind(lapsed_turn)
    .bind(POSTURE)
    .bind(PROVIDER)
    .bind(MODEL)
    .execute(&mut *conn)
    .await
    .expect("seed lapsed active run");
}

async fn assert_lapsed_run_billed(db: &afd_db::Db, lapsed_run: &af_core::id::Uuid7) {
    let mut conn = db.acquire().await.expect("conn");
    let (status, billed, metered_capped): (String, bool, bool) = sqlx::query_as(
        "SELECT status, billed_at IS NOT NULL, last_metered_at <= run_expires_at \
         FROM exec.attempts WHERE id = $1",
    )
    .bind(lapsed_run)
    .fetch_one(&mut *conn)
    .await
    .expect("read reaped run");
    assert_eq!(status, "expired");
    assert!(billed, "lapsed run must have billed_at stamped");
    assert!(
        metered_capped,
        "lapsed run metering must not advance past run_expires_at"
    );
    let runtime_lines: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM billing.usage_events WHERE run_id = $1 AND kind = 'runtime'",
    )
    .bind(lapsed_run)
    .fetch_one(&mut *conn)
    .await
    .expect("count runtime usage lines");
    assert_eq!(runtime_lines, 1, "tail runtime slice billed once");
}

/// Dimension 4.3 — `HeadRefresh::Unavailable` schedules bounded exponential backoff timers
/// (`2s, 4s, 8s, 16s, 32s`) stopping at 5 retries (`blocked`), and `Pause`/`Cancel` stamps
/// `cancel_requested_at` and publishes `Command::Cancel` immediately (`M266_001` §4).
#[tokio::test]
async fn integration_head_refresh_backoff_and_immediate_task_cancel() {
    exercise(async |case| Box::pin(verify_backoff_and_immediate_cancel(case)).await).await;
}

async fn verify_backoff_and_immediate_cancel(case: &Case) {
    let db = &case.held.fixtures.database;
    let fixture = Decisions::create(case).await;
    let [pr_task_id, pause_task_id, cancel_task_id] = bind_shared_pr_tasks(
        &fixture,
        &["backoff-pr-task", "pause-cancel-task", "hard-cancel-task"],
    )
    .await
    .try_into()
    .expect("three bound PR tasks");

    // Point GitHub client to a server that returns HTTP 503 so `refresh_head` returns `Unavailable`.
    let server = Server::start(vec![json!({
        "fixture_request": {"method": "GET", "path": "/repos/example/linkwarden/pulls/101"},
        "response": {
            "fixture_http_status": 503,
            "fixture_http_body": {"message": "service unavailable"}
        }
    })])
    .await;
    let tasks = github_authority::tasks(&fixture, &server).await;
    let approved = {
        let mut conn = db.acquire().await.expect("conn");
        Approved::read_on(&mut conn, &case.scope.fleet_id)
            .await
            .expect("approved grants")
    };
    assert_eq!(
        tasks
            .refresh_head(case.scope.clone(), pr_task_id.clone(), &approved)
            .await
            .expect("refresh head call"),
        HeadRefresh::Unavailable
    );
    server.finish().await;

    // Schedule 5 consecutive retries and verify exact delays: 2s, 4s, 8s, 16s, 32s.
    let base = clock::now();
    for attempt in 0..HEAD_REFRESH_MAX_RETRIES {
        let outcome = tasks
            .schedule_head_refresh_retry(case.scope.clone(), pr_task_id.clone(), base)
            .await
            .expect("schedule head refresh retry");
        let expected_delay = head_refresh_retry_delay(attempt);
        assert_eq!(
            expected_delay,
            Duration::from_secs(2u64 << attempt),
            "exponential backoff schedule"
        );
        match outcome {
            HeadRefreshRetryOutcome::Scheduled {
                attempt: got,
                fire_at,
            } => {
                assert_eq!(got, attempt + 1);
                assert_eq!(fire_at, clock::after(base, expected_delay));
            }
            other => panic!(
                "expected Scheduled on attempt {}, got {other:?}",
                attempt + 1
            ),
        }
        // Duplicate call while active timer is still pending must not insert a second row.
        assert_eq!(
            tasks
                .schedule_head_refresh_retry(case.scope.clone(), pr_task_id.clone(), base)
                .await
                .expect("dedup active retry"),
            HeadRefreshRetryOutcome::AlreadyScheduled
        );
        age_head_refresh_retry_timer(db, &pr_task_id).await;
        let claimed = claim_batch(db).await.expect("claim head_refresh_retry");
        assert!(
            claimed
                .iter()
                .any(|t| t.durable_task_id.as_ref() == Some(&pr_task_id)),
            "head_refresh_retry timer claimed"
        );
    }

    // 6th unavailable attempt exceeds 5 retries -> transitions task to `blocked`.
    let final_outcome = tasks
        .schedule_head_refresh_retry(case.scope.clone(), pr_task_id.clone(), base)
        .await
        .expect("block after 5 retries");
    assert_eq!(final_outcome, HeadRefreshRetryOutcome::Blocked);
    let snapshot = tasks
        .read(&case.scope, &pr_task_id)
        .await
        .expect("read blocked task");
    assert_eq!(snapshot.context.state, DurableTaskState::Blocked);

    verify_immediate_pause_and_cancel(case, &tasks, pause_task_id, cancel_task_id).await;
    fixture.model.finish().await.expect("model cleanup");
}

async fn age_head_refresh_retry_timer(db: &afd_db::Db, pr_task_id: &af_core::id::Uuid7) {
    let mut conn = db.acquire().await.expect("conn");
    sqlx::query(
        "UPDATE thread.timers SET fire_at = $1 \
         WHERE durable_task_id = $2 AND timer_type = 'head_refresh_retry' \
           AND fired_at IS NULL AND cancelled_at IS NULL",
    )
    .bind(clock::before(clock::now(), Duration::from_secs(1)).to_sqlx())
    .bind(pr_task_id)
    .execute(&mut *conn)
    .await
    .expect("age retry timer");
}

async fn verify_immediate_pause_and_cancel(
    case: &Case,
    tasks: &afd_fleet::durable_task::DurableTasks,
    pause_task_id: af_core::id::Uuid7,
    cancel_task_id: af_core::id::Uuid7,
) {
    let db = &case.held.fixtures.database;
    for (active_task_id, control) in [
        (pause_task_id, DurableTaskControl::Pause),
        (cancel_task_id, DurableTaskControl::Cancel),
    ] {
        let active_run_id = mint_id();
        {
            let mut conn = db.acquire().await.expect("conn");
            sqlx::query("UPDATE fleet.durable_tasks SET status = 'running' WHERE id = $1")
                .bind(&active_task_id)
                .execute(&mut *conn)
                .await
                .expect("mark task running");
            sqlx::query(
                "INSERT INTO exec.attempts \
                 (id, lane_id, runner_id, fleet_id, workspace_id, tenant_id, turn_id, turn_created_at, \
                  posture, provider, model, last_metered_at, fencing_token, run_expires_at, \
                  status, durable_task_id, created_at, updated_at) \
                 VALUES ($1, $9, $2, $3, $4, (SELECT tenant_id FROM fleet.fleets WHERE id = $3), \
                         $5, now(), $6, $7, $8, now(), 50, now() + interval '60 seconds', \
                         'active', $9, now(), now())",
            )
            .bind(&active_run_id)
            .bind(&case.held.runner)
            .bind(&case.scope.fleet_id)
            .bind(&case.scope.workspace_id)
            .bind(&case.held.turn_id)
            .bind(POSTURE)
            .bind(PROVIDER)
            .bind(MODEL)
            .bind(&active_task_id)
            .execute(&mut *conn)
            .await
            .expect("seed active task run")
        };
        let mut runner_cmds = case
            .held
            .fixtures
            .bus()
            .subscribe(&Subject::RunnerCommand(case.held.runner.clone()))
            .await
            .expect("subscribe runner commands");

        let before = tasks
            .read(&case.scope, &active_task_id)
            .await
            .expect("read running task");
        tasks
            .control(
                &case.scope,
                &active_task_id,
                &before.etag(),
                before.context.generation,
                control,
            )
            .await
            .expect("apply pause/cancel control");

        let cancel_stamped: bool = sqlx::query_scalar(
            "SELECT cancel_requested_at IS NOT NULL FROM exec.attempts WHERE id = $1",
        )
        .bind(&active_run_id)
        .fetch_one(&mut *db.acquire().await.expect("conn"))
        .await
        .expect("read cancel_requested_at");
        assert!(
            cancel_stamped,
            "{control:?} must stamp exec.attempts.cancel_requested_at inside control transaction"
        );

        let received = tokio::time::timeout(Duration::from_secs(2), runner_cmds.recv())
            .await
            .expect("Command::Cancel published immediately without waiting 10s")
            .expect("command frame");
        let Received::Message(message) = received else {
            panic!("expected Command::Cancel message frame, got {received:?}");
        };
        let parsed: Command = serde_json::from_str(&message.payload).expect("decode Command");
        assert_eq!(
            parsed,
            Command::Cancel {
                run_id: active_run_id
            }
        );
    }
}
