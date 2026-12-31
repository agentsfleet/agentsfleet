//! A note addressed to the running task itself must reach its next assignment.

use af_core::id::Uuid7;
use af_wire::durable_task::{
    DecisionDurableTaskVersion, DurableTaskDisposition, DurableTaskReport,
};
use afd_fleet::{
    durable_task::{DurableTaskControl, DurableTaskLifecycle as _},
    run::write_fence::WriteFence,
    subagent::SendSubagentMessage,
};
use std::sync::Arc;

use super::super::flat_continuation::seed_ready_task_checkpoint;
use super::{
    Acquired, Case, Issued, assign, assign_and_issue, bind_tasks, exercise, plain_report,
    raise_worker_capacity,
};

// Value: protects=a task receiving its own follow-up; fails_when=the queue
// loses the task generation or sender; why_new=chat and child queues have no
// task generation; seam=send_message, report and subsequent lane selection.
#[tokio::test]
async fn test_integration_task_self_message_reaches_the_next_assignment() {
    exercise(async |case| {
        let (task, note) = Box::pin(settle_note(case, DurableTaskDisposition::Continue)).await;
        let held = &case.held;
        let next = assign(case, &held.runs, &held.runner).await;
        assert_eq!(next.turn_id, note);
        assert_eq!(next.actor, format!("subagent:{task}"));
        assert_eq!(next.durable_task_id, Some(task));
    })
    .await;
}

// Value: protects=one issued run bearing the original sender; fails_when=a
// note can be selected but cannot start or is reissued; why_new=select does
// not exercise run creation; seam=Runs::issue and live task standing.
#[tokio::test]
async fn test_integration_issued_self_note_retains_sender_and_task() {
    exercise(async |case| {
        let (task, note) = Box::pin(settle_note(case, DurableTaskDisposition::Continue)).await;
        let held = &case.held;
        let (assigned, issued) = assign_and_issue(case, &held.runs, &held.runner).await;
        let standing = held
            .fixtures
            .plane()
            .standing(&held.runner, issued.run_id, assigned.fence.as_u64())
            .await
            .expect("the note starts a task run");
        assert_eq!(standing.turn_id, note);
        assert_eq!(standing.actor, format!("subagent:{task}"));
        assert_eq!(standing.lane_id, task);
        let attempts: i64 =
            sqlx::query_scalar("SELECT count(*) FROM loops.runs WHERE turn_id = $1")
                .bind(note)
                .fetch_one(&mut *super::conn(case).await)
                .await
                .expect("count task note attempts");
        assert_eq!(attempts, 1);
    })
    .await;
}

// Value: protects=blocked tasks retaining message history; fails_when=a
// self-note restarts the task or stays in the active queue; why_new=ready
// settlement deliberately requeues notes; seam=real task report and inbox.
#[tokio::test]
async fn test_integration_blocked_task_archives_the_pending_note() {
    exercise(async |case| {
        let (task, note) = Box::pin(settle_note(case, DurableTaskDisposition::Blocked)).await;
        let (active, archived, status): (bool, bool, String) = sqlx::query_as(
            "SELECT EXISTS(SELECT 1 FROM loops.active_turns WHERE id = $1),
                    EXISTS(SELECT 1 FROM loops.done_turns WHERE id = $1 AND thread_id = $2),
                    status FROM fleet.tasks WHERE id = $2",
        )
        .bind(note)
        .bind(task)
        .fetch_one(&mut *super::conn(case).await)
        .await
        .expect("read task and inbox");
        assert!(!active);
        assert!(archived);
        assert_eq!(
            status,
            af_wire::durable_task::DurableTaskState::Blocked.as_str()
        );
    })
    .await;
}

// Value: protects=human pause and resume with a pending note; fails_when=
// an older generation masks the new wake; why_new=report settlement and
// control use separate SQL; seam=live task controls followed by assignment.
#[tokio::test]
async fn test_integration_task_pause_retires_an_obsolete_note_before_resume() {
    exercise(async |case| {
        let (task, note) = Box::pin(settle_note(case, DurableTaskDisposition::Continue)).await;
        let mut snapshot = case.tasks.read(&case.scope, &task).await.expect("task");
        for action in [DurableTaskControl::Pause, DurableTaskControl::Resume] {
            snapshot = case
                .tasks
                .control(
                    &case.scope,
                    &task,
                    &snapshot.etag(),
                    snapshot.context.generation,
                    action,
                )
                .await
                .expect("control");
        }
        let archived: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM loops.done_turns WHERE id = $1 AND thread_id = $2)",
        )
        .bind(&note)
        .bind(&task)
        .fetch_one(&mut *super::conn(case).await)
        .await
        .expect("archived note");
        assert!(archived);
        let next = assign(case, &case.held.runs, &case.held.runner).await;
        assert_ne!(next.turn_id, note);
        assert_eq!(next.durable_task_id, Some(task));
    })
    .await;
}

async fn settle_note(case: &Case, disposition: DurableTaskDisposition) -> (Uuid7, Uuid7) {
    raise_worker_capacity(case, 4).await;
    let [task] = bind_tasks(case, 1).await.try_into().expect("one task");
    let held = &case.held;
    let (acquired, issued) = assign_and_issue(case, &held.runs, &held.runner).await;
    let fence = acquired.fence.as_u64();
    let plane = held.fixtures.plane();
    let standing = plane
        .standing(&held.runner, issued.run_id.clone(), fence)
        .await
        .expect("task standing");
    assert_eq!(standing.lane_id, task);
    let note = held
        .runs
        .send_subagent_message(
            &standing,
            SendSubagentMessage {
                recipient_lane_id: &task,
                message: "part two",
            },
            &WriteFence::new(held.runner.clone(), issued.run_id.clone(), fence),
            af_core::clock::now(),
        )
        .await
        .expect("task sends note to itself");
    settle_task(case, &task, &acquired, &issued, disposition).await;
    (task, note.message_id)
}

async fn settle_task(
    case: &Case,
    task: &Uuid7,
    acquired: &Acquired,
    issued: &Issued,
    disposition: DurableTaskDisposition,
) {
    let held = &case.held;
    let fence = acquired.fence.as_u64();
    let mut plane = held.fixtures.plane();
    plane.durable_task_reports = Some(Arc::new(case.tasks.clone()));
    let checkpoint = seed_ready_task_checkpoint(case, task, &issued.run_id, fence).await;
    let mut report = plain_report(
        issued.run_id.as_str(),
        acquired.turn_id.as_str(),
        fence,
        None,
    );
    report.durable_task = Some(DurableTaskReport {
        durable_task: DecisionDurableTaskVersion {
            durable_task_id: task.to_string(),
            generation: 1,
        },
        disposition,
        decision_call_id: None,
        checkpoint_id: Some(checkpoint.to_string()),
        covered_input_sequence: 0,
        effect_watermark: 0,
    });
    let mut clock = af_observability::verb_span::VerbClock::untimed();
    plane
        .report_with(
            &held.runner,
            &report,
            af_core::clock::now(),
            None,
            &mut clock,
        )
        .await
        .expect("first task turn settles");
}
