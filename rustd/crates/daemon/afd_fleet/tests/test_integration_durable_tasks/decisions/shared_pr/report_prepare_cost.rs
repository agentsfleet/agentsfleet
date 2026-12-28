//! Statement cost proofs for `report/prepare::{snapshot, load_running_pr}`
//! reading `bound_pr` directly from `DurableTaskSnapshot` (no `native_target.sql`).

use std::{borrow::Cow, sync::Arc};

use af_core::id::Uuid7;
use af_wire::{
    durable_task::{DecisionDurableTaskVersion, DurableTaskDisposition, DurableTaskReport},
    report::{FailureClass, Outcome, ReportCheckpoint, ReportRequest, ReportTelemetry},
};
use afd_db::test_util::statements::{Window, counted_database};
use afd_fleet::{
    durable_task::{DurableTaskReportOwner as _, DurableTasks},
    test_util::github::{Server, script_head_check, script_head_moved},
};

use super::{
    super::super::fixture::Case,
    super::{fixture::Decisions, github_authority},
    fixture::{
        H0, H1, IssuedTaskRun, T1, assign_task, bind_shared_pr_tasks, enable_task_runner,
        settle_chat_run,
    },
};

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

async fn assert_pr_prepare_costs(
    case: &Case,
    owner: &afd_db::Db,
    tasks: &DurableTasks,
    server: &Server,
    task_id: &Uuid7,
    run: &IssuedTaskRun,
) {
    let pool = &case.held.fixtures.database;
    let semantic = report_req(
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
    let acq_before = pool.acquires();
    let window = Window::open(owner).await;
    let prepared = tasks
        .prepare_report(run.durable_run(&case.held.runner), &semantic)
        .await
        .expect("semantic prepare succeeds");
    let snap_ran = window.close().await;
    assert!(prepared.is_some());
    assert_eq!(pool.acquires() - acq_before, 1);
    assert_eq!(
        snap_ran.calls_containing("SELECT target FROM fleet.tasks"),
        0
    );
    // Semantic prepare budget: 4 SQL statements (guard::run, LOCK_DURABLE_TASK, read.sql, hold_github_authority).
    assert_eq!(snap_ran.total(), 4, "{:?}", snap_ran.statements());

    // Non-posture prepare_moved_head exercises load_running_pr without GitHub session minting.
    let plain_err = report_req(run, Outcome::FleetError, None, None);
    let acq_before = pool.acquires();
    let window = Window::open(owner).await;
    let none = tasks
        .prepare_report(run.durable_run(&case.held.runner), &plain_err)
        .await
        .expect("non-posture prepare");
    let load_ran = window.close().await;
    assert!(none.is_none());
    assert_eq!(pool.acquires() - acq_before, 1);
    assert_eq!(
        load_ran.calls_containing("SELECT target FROM fleet.tasks"),
        0
    );
    // Non-posture prepare budget: 3 SQL statements (guard::run, read.sql, head_moved_in_run.sql).
    assert_eq!(load_ran.total(), 3, "{:?}", load_ran.statements());

    // StartupPosture moved-head path prepares restart using snapshot.bound_pr directly.
    script_head_moved(server, H1, T1);
    let posture = report_req(
        run,
        Outcome::FleetError,
        Some(FailureClass::StartupPosture),
        None,
    );
    let window = Window::open(owner).await;
    let moved = tasks
        .prepare_report(run.durable_run(&case.held.runner), &posture)
        .await
        .expect("startup posture moved-head prepare");
    let moved_ran = window.close().await;
    assert!(moved.is_some());
    assert_eq!(
        moved_ran.calls_containing("SELECT target FROM fleet.tasks"),
        0
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_report_prepare_uses_snapshot_bound_pr_without_native_target() {
    let (lane, owner) = counted_database().await;
    let case = Case::create(&lane).await;
    let fixture = Decisions::create(&case).await;
    let _default = crate::test_integration_run_gates::seed::seed_provider_resolution(
        &case.held.fixtures,
        &case.held.fleet,
    )
    .await;
    enable_task_runner(&case, 4).await;
    let [task_id] = bind_shared_pr_tasks(&fixture, &["prepare-cost"])
        .await
        .try_into()
        .expect("one PR task");
    let server = Server::start(vec![]).await;
    let tasks = github_authority::publisher(&fixture, &server).await;
    let mut plane = case.held.fixtures.plane();
    plane.durable_task_reports = Some(Arc::new(tasks.clone()));
    settle_chat_run(&plane, &case).await;

    script_head_check(&server, H0);
    let run = assign_task(&plane, &case).await.expect("PR task assigned");
    Box::pin(assert_pr_prepare_costs(
        &case, &owner, &tasks, &server, &task_id, &run,
    ))
    .await;

    // ApiOnly running task returns None from load_running_pr without querying head_moved_in_run.
    let api_case = Case::create(&lane).await;
    let api_fixture = Decisions::create(&api_case).await;
    let _api_task = api_fixture.bind_api_only_goal().await;
    let mut api_req = super::super::super::report_settlement::request(&api_case, None);
    api_req.outcome = Outcome::FleetError;
    api_req.failure_reason = Some(FailureClass::StartupPosture);
    let window = Window::open(&owner).await;
    let api_none = api_fixture
        .tasks
        .prepare_report(api_case.run(), &api_req)
        .await
        .expect("api-only prepare_moved_head");
    let api_ran = window.close().await;
    assert!(api_none.is_none());
    assert_eq!(
        api_ran.calls_containing("SELECT target FROM fleet.tasks"),
        0
    );
    assert_eq!(
        api_ran.calls_containing("IS DISTINCT FROM e.expected_head"),
        0
    );
    assert_eq!(api_ran.total(), 2, "{:?}", api_ran.statements());

    server.finish().await;
    api_fixture.model.finish().await.expect("api cleanup");
    api_case.held.fixtures.cleanup().await;
    fixture.model.finish().await.expect("fixture cleanup");
    owner.close().await;
    case.held.fixtures.cleanup().await;
    lane.cleanup().await;
}
