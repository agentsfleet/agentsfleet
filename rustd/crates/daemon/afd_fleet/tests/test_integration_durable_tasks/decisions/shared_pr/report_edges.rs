//! Edge coverage for startup-posture moved-head restarts and commit-time GitHub
//! evidence rechecks (`report/prepare.rs`, `report/settle.rs`, `report/evidence.rs`).

use std::{borrow::Cow, sync::Arc};

use af_core::id::Uuid7;
use af_observability::verb_span::{ReportStage, VerbClock};
use af_wire::{
    durable_task::{
        DecisionDurableTaskVersion, DurableTaskDisposition, DurableTaskReport, DurableTaskState,
    },
    report::{FailureClass, Outcome, ReportCheckpoint, ReportRequest, ReportTelemetry},
};
use afd_fleet::{
    durable_task::{DurableTaskLifecycle as _, DurableTaskRefusal, DurableTaskReportOwner as _},
    run::RunService,
};
use sqlx::Connection as _;

use super::{
    super::super::fixture::{Case, exercise},
    super::{fixture::Decisions, github_authority},
    fixture::{
        H0, H1, IssuedTaskRun, T1, T2, assign_task, bind_shared_pr_tasks, effect_input,
        enable_task_runner, settle_chat_run, target_head_tree,
    },
    head_edges::wait_for_blocked_waiter,
};
use afd_fleet::test_util::github::{Server, script_head_check, script_head_moved};

#[tokio::test]
async fn test_integration_startup_posture_and_commit_evidence_edges() {
    exercise(startup_posture_and_moved_report_edges).await;
    exercise(commit_time_github_evidence_edges).await;
}

fn report_req(
    run: &IssuedTaskRun,
    outcome: Outcome,
    failure: Option<FailureClass>,
    durable_task: Option<DurableTaskReport>,
) -> ReportRequest<'_> {
    ReportRequest {
        effort_fallback: None,
        artifacts: Vec::new(),
        run_id: Cow::Borrowed(run.run_id.as_str()),
        turn_id: Cow::Borrowed(run.turn_id.as_str()),
        fencing_token: run.fence,
        outcome,
        failure_reason: failure,
        failure_detail: Cow::Borrowed(""),
        response_text: Cow::Borrowed("blocked"),
        tokens: 1,
        requests: af_wire::usage::RequestLines::default(),
        checkpoint: ReportCheckpoint {
            last_turn_id: Cow::Borrowed(run.turn_id.as_str()),
        },
        memory: Vec::new(),
        telemetry: ReportTelemetry {
            time_to_first_token_ms: 0,
            wall_ms: 1000,
            segments: None,
        },
        tool_calls: None,
        parked_until: None,
        durable_task,
        folded_through_sequence: None,
        share_overlay: None,
    }
}

async fn assign_pair(
    plane: &RunService,
    case: &Case,
    server: &Server,
    task_a: &Uuid7,
    task_b: &Uuid7,
) -> (IssuedTaskRun, IssuedTaskRun) {
    script_head_check(server, H0);
    let first = assign_task(plane, case).await.expect("first task");
    script_head_check(server, H0);
    let second = assign_task(plane, case).await.expect("second task");
    let (run_a, run_b) = if first.task.durable_task_id == task_a.as_str() {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(run_a.task.durable_task_id, task_a.as_str());
    assert_eq!(run_b.task.durable_task_id, task_b.as_str());
    (run_a, run_b)
}

async fn startup_posture_and_moved_report_edges(case: &Case) {
    let fixture = Decisions::create(case).await;
    let _default = crate::test_integration_run_gates::seed::seed_provider_resolution(
        &case.held.fixtures,
        &case.held.fleet,
    )
    .await;
    enable_task_runner(case, 4).await;
    let [task_a, task_b] = bind_shared_pr_tasks(&fixture, &["posture-a", "posture-b"])
        .await
        .try_into()
        .expect("two tasks");
    let server = Server::start(vec![]).await;
    let tasks = github_authority::publisher(&fixture, &server).await;
    let mut plane = case.held.fixtures.plane();
    plane.durable_task_reports = Some(Arc::new(tasks.clone()));

    let chat_req = super::super::super::report_settlement::request(case, None);
    assert!(
        tasks
            .prepare_report(case.run(), &chat_req)
            .await
            .expect("chat prepare")
            .is_none()
    );
    settle_chat_run(&plane, case).await;

    let (run_a, run_b) = assign_pair(&plane, case, &server, &task_a, &task_b).await;
    assert_startup_posture_prepares(case, &tasks, &plane, &server, &task_a, &run_a).await;
    assert_moved_head_semantic_report(case, &tasks, &plane, &server, &task_b, &run_b).await;

    server.finish().await;
    fixture.model.finish().await.expect("cleanup");
}

async fn assert_startup_posture_prepares(
    case: &Case,
    tasks: &afd_fleet::durable_task::DurableTasks,
    plane: &RunService,
    server: &Server,
    task_a: &Uuid7,
    run_a: &IssuedTaskRun,
) {
    let plain_err = report_req(run_a, Outcome::FleetError, None, None);
    assert!(
        tasks
            .prepare_report(run_a.durable_run(&case.held.runner), &plain_err)
            .await
            .expect("non-posture prepare")
            .is_none()
    );
    script_head_check(server, H0);
    let posture = report_req(
        run_a,
        Outcome::FleetError,
        Some(FailureClass::StartupPosture),
        None,
    );
    assert!(
        tasks
            .prepare_report(run_a.durable_run(&case.held.runner), &posture)
            .await
            .expect("unchanged head prepare")
            .is_none()
    );
    script_head_moved(server, H1, T1);
    commit_report(plane, case, &posture).await;
    let after_a = tasks.read(&case.scope, task_a).await.expect("read A");
    assert_eq!(after_a.context.state, DurableTaskState::Ready);
    assert_eq!(target_head_tree(&after_a.context.target), Some((H1, T1)));
}

async fn assert_moved_head_semantic_report(
    case: &Case,
    tasks: &afd_fleet::durable_task::DurableTasks,
    plane: &RunService,
    server: &Server,
    task_b: &Uuid7,
    run_b: &IssuedTaskRun,
) {
    script_head_moved(server, H1, T1);
    let stale_publish = effect_input(case, run_b, H0, T2, "OTHER.md", "Zml4Mg==").await;
    assert_eq!(
        tasks
            .publish_effect(run_b.durable_run(&case.held.runner), &stale_publish)
            .await
            .expect_err("publish refused on moved head")
            .code(),
        DurableTaskRefusal::StaleState.code()
    );
    let semantic_blocked = report_req(
        run_b,
        Outcome::Processed,
        None,
        Some(DurableTaskReport {
            durable_task: DecisionDurableTaskVersion {
                durable_task_id: task_b.to_string(),
                generation: run_b.task.generation,
            },
            disposition: DurableTaskDisposition::Blocked,
            decision_call_id: None,
            checkpoint_id: None,
            covered_input_sequence: 0,
            effect_watermark: 0,
        }),
    );
    commit_report(plane, case, &semantic_blocked).await;
    let after_b = tasks.read(&case.scope, task_b).await.expect("read B");
    assert_eq!(after_b.context.state, DurableTaskState::Ready);
    assert_eq!(target_head_tree(&after_b.context.target), Some((H1, T1)));
}

async fn commit_report(plane: &RunService, case: &Case, req: &ReportRequest<'_>) {
    plane
        .report_with(
            &case.held.runner,
            req,
            af_core::clock::now(),
            None,
            &mut VerbClock::<ReportStage>::untimed(),
        )
        .await
        .expect("commit report");
}

async fn commit_time_github_evidence_edges(case: &Case) {
    let fixture = Decisions::create(case).await;
    let _default = crate::test_integration_run_gates::seed::seed_provider_resolution(
        &case.held.fixtures,
        &case.held.fleet,
    )
    .await;
    enable_task_runner(case, 4).await;
    let [task_a, task_b] = bind_shared_pr_tasks(&fixture, &["ev-bind", "ev-conn"])
        .await
        .try_into()
        .expect("two tasks");
    let server = Server::start(vec![]).await;
    let tasks = github_authority::tasks(&fixture, &server).await;
    let mut plane = case.held.fixtures.plane();
    plane.durable_task_reports = Some(Arc::new(tasks.clone()));
    settle_chat_run(&plane, case).await;

    let (run_a, run_b) = assign_pair(&plane, case, &server, &task_a, &task_b).await;

    Box::pin(race_report_with_mutation(
        case,
        &plane,
        &task_a,
        &run_a,
        "INSERT INTO fleet.access_restrictions (id, fleet_id, resource_namespace, resource_name, created_at) \
         VALUES (gen_random_uuid(), $1, 'vault', 'github', now())",
        &case.scope.fleet_id,
    ))
    .await;
    assert_eq!(
        tasks
            .read(&case.scope, &task_a)
            .await
            .expect("A")
            .context
            .state,
        DurableTaskState::Blocked
    );

    sqlx::query("DELETE FROM fleet.access_restrictions WHERE fleet_id = $1")
        .bind(&case.scope.fleet_id)
        .execute(&mut *case.held.fixtures.database.acquire().await.expect("db"))
        .await
        .expect("lift github restriction");
    Box::pin(race_report_with_mutation(
        case,
        &plane,
        &task_b,
        &run_b,
        "DELETE FROM app.connections WHERE tenant_id = $1",
        &case.held.acquired.opened.tenant_id,
    ))
    .await;
    assert_eq!(
        tasks
            .read(&case.scope, &task_b)
            .await
            .expect("B")
            .context
            .state,
        DurableTaskState::Blocked
    );

    server.finish().await;
    fixture.model.finish().await.expect("cleanup");
}

async fn race_report_with_mutation(
    case: &Case,
    plane: &RunService,
    task_id: &Uuid7,
    run: &IssuedTaskRun,
    sql: &'static str,
    bind_id: &Uuid7,
) {
    let mut holder = case.held.fixtures.database.acquire().await.expect("holder");
    let mut tx = holder.begin().await.expect("tx");
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *tx)
        .await
        .expect("pid");
    let _: Uuid7 = sqlx::query_scalar("SELECT id FROM loops.active_turns WHERE id = $1 FOR UPDATE")
        .bind(Uuid7::parse(&run.turn_id).expect("turn id"))
        .fetch_one(&mut *tx)
        .await
        .expect("lock turn");
    let req = report_req(
        run,
        Outcome::Processed,
        None,
        Some(DurableTaskReport {
            durable_task: DecisionDurableTaskVersion {
                durable_task_id: task_id.to_string(),
                generation: run.task.generation,
            },
            disposition: DurableTaskDisposition::Blocked,
            decision_call_id: None,
            checkpoint_id: None,
            covered_input_sequence: 0,
            effect_watermark: 0,
        }),
    );
    let fut = commit_report(plane, case, &req);
    let mutate = async {
        wait_for_blocked_waiter(&case.held.fixtures.database, pid).await;
        sqlx::query(sql)
            .bind(bind_id)
            .execute(&mut *tx)
            .await
            .expect("mutate");
        tx.commit().await.expect("commit");
    };
    tokio::join!(fut, mutate);
}
