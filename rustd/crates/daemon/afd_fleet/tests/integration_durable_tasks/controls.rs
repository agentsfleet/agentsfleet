//! Human controls retain the entire accepted goal and cumulative measurements.

use af_core::{error_code, id::Uuid7};
use af_wire::durable_task::DurableTaskState;
use afd_fleet::durable_task::{DurableTaskControl, DurableTaskLifecycle as _, DurableTaskSnapshot};

use sqlx::Connection as _;

use super::fixture::{Case, exercise};

#[tokio::test]
async fn pause_resume_and_cancel_preserve_progress_and_enqueue_only_real_transitions() {
    exercise(control).await;
}

/// A turn being admitted holds its thread's key share, through the turn's foreign
/// key, until it commits. A control that locked the thread any harder would wait
/// behind it, and the two would deadlock once the control asked for the fleet row
/// the admission holds.
#[tokio::test]
async fn a_control_proceeds_while_a_turn_insert_holds_the_threads_key_share() {
    exercise(async |case: &Case| {
        let (tasks, scope) = (&case.tasks, &case.scope);
        let bindings = tasks
            .bind(case.run(), &case.plan("held-thread-goal", 1))
            .await
            .expect("initial goal");
        let task = bindings
            .items
            .first()
            .expect("active task")
            .durable_task_id
            .as_ref()
            .expect("accepted new-work item owns a task");
        let initial = tasks.read(scope, task).await.expect("current goal");
        let mut holder = case
            .held
            .fixtures
            .database
            .acquire()
            .await
            .expect("a connection");
        let mut admitting = holder.begin().await.expect("the admission's transaction");
        sqlx::query("SELECT fleet_id FROM thread.threads WHERE fleet_id = $1 FOR KEY SHARE")
            .bind(&case.held.fleet)
            .execute(&mut *admitting)
            .await
            .expect("a turn insert holds the thread's key share");

        let paused = tasks
            .control(
                scope,
                task,
                &initial.etag(),
                initial.context.generation,
                DurableTaskControl::Pause,
            )
            .await
            .expect("a key share on the thread does not hold a control up");

        assert_eq!(paused.context.state, DurableTaskState::Paused);
        admitting.rollback().await.expect("the admission ends");
    })
    .await;
}

async fn control(case: &Case) {
    let (tasks, scope) = (&case.tasks, &case.scope);
    let bindings = tasks
        .bind(case.run(), &case.plan("controlled-goals", 3))
        .await
        .expect("initial goals");
    let task = bindings
        .items
        .first()
        .expect("active task")
        .durable_task_id
        .as_ref()
        .expect("accepted new-work item owns a task");
    sqlx::query("UPDATE fleet.durable_tasks SET used_model_nanos=50000,used_running_nanos=5000000000,used_decision_calls=2 WHERE id=$1")
        .bind(task).execute(&mut *case.held.fixtures.database.acquire().await.expect("usage connection"))
        .await.expect("earlier measured work");
    let initial = tasks
        .read(scope, task)
        .await
        .expect("measured current goal");
    let paused = pause(case, task, initial).await;
    let resumed = resume(case, task, paused).await;
    cancel(case, task, resumed).await;
}

async fn pause(case: &Case, task: &Uuid7, initial: DurableTaskSnapshot) -> DurableTaskSnapshot {
    let (tasks, scope) = (&case.tasks, &case.scope);
    let mut expected = initial.clone();
    expected.context.state = DurableTaskState::Paused;
    expected.context.generation += 1;
    expected.context.stop_generation += 1;
    expected.resource_version += 1;
    let paused = tasks
        .control(
            scope,
            task,
            &initial.etag(),
            initial.context.generation,
            DurableTaskControl::Pause,
        )
        .await
        .expect("pause");
    assert_eq!(
        paused, expected,
        "pause preserves all goals, cursors, budget and usage"
    );
    assert_eq!(
        tasks
            .control(
                scope,
                task,
                &paused.etag(),
                paused.context.generation,
                DurableTaskControl::Pause
            )
            .await
            .expect("idempotent pause"),
        paused
    );
    // The source turn, three continuations, and one pause stop report (`M265_001` §5).
    assert_eq!(case.counts().await, (3, 3, 5));

    paused
}

async fn resume(case: &Case, task: &Uuid7, paused: DurableTaskSnapshot) -> DurableTaskSnapshot {
    let (tasks, scope) = (&case.tasks, &case.scope);
    let mut expected = paused.clone();
    expected.context.state = DurableTaskState::Ready;
    expected.context.generation += 1;
    expected.resource_version += 1;
    let resumed = tasks
        .control(
            scope,
            task,
            &paused.etag(),
            paused.context.generation,
            DurableTaskControl::Resume,
        )
        .await
        .expect("resume");
    assert_eq!(resumed, expected);
    assert_eq!(
        case.counts().await,
        (3, 3, 6),
        "one generation-bound continuation"
    );
    assert_eq!(
        tasks
            .control(
                scope,
                task,
                &resumed.etag(),
                resumed.context.generation,
                DurableTaskControl::Resume
            )
            .await
            .expect("idempotent ready"),
        resumed
    );
    let stale = tasks
        .control(
            scope,
            task,
            &paused.etag(),
            paused.context.generation,
            DurableTaskControl::Resume,
        )
        .await
        .expect_err("old version cannot repeat a transition");
    assert_eq!(stale.code(), error_code::DURABLE_TASK_PRECONDITION_FAILED);
    assert_eq!(case.counts().await, (3, 3, 6));

    resumed
}

async fn cancel(case: &Case, task: &Uuid7, resumed: DurableTaskSnapshot) {
    let (tasks, scope) = (&case.tasks, &case.scope);
    let mut expected = resumed.clone();
    expected.context.state = DurableTaskState::Cancelled;
    expected.context.generation += 1;
    expected.context.stop_generation += 1;
    expected.resource_version += 1;
    let cancelled = tasks
        .control(
            scope,
            task,
            &resumed.etag(),
            resumed.context.generation,
            DurableTaskControl::Cancel,
        )
        .await
        .expect("cancel");
    assert_eq!(cancelled, expected);
    assert_eq!(
        tasks
            .control(
                scope,
                task,
                &cancelled.etag(),
                cancelled.context.generation,
                DurableTaskControl::Cancel
            )
            .await
            .expect("idempotent cancel"),
        cancelled
    );
    terminal_is_retained(case, task, &cancelled).await;
}

async fn terminal_is_retained(case: &Case, task: &Uuid7, cancelled: &DurableTaskSnapshot) {
    let (tasks, scope) = (&case.tasks, &case.scope);
    for action in [DurableTaskControl::Pause, DurableTaskControl::Resume] {
        let denied = tasks
            .control(
                scope,
                task,
                &cancelled.etag(),
                cancelled.context.generation,
                action,
            )
            .await
            .expect_err("terminal work cannot restart");
        assert_eq!(denied.code(), error_code::DURABLE_TASK_STALE_STATE);
    }
    assert_eq!(
        tasks
            .read(scope, task)
            .await
            .expect("terminal retained read"),
        *cancelled
    );
    assert_eq!(
        tasks
            .list(scope, None, 16)
            .await
            .expect("unfinished work list")
            .items
            .len(),
        2
    );
    assert_eq!(case.counts().await, (3, 3, 7));
}
