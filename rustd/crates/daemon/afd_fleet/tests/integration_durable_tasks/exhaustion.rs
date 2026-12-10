//! A task carries no lifetime, running-time, run, publication or decision-call
//! cap: however much it has used and however old it is, a resume admits it.

use af_core::id::Uuid7;
use af_wire::durable_task::DurableTaskState;
use afd_fleet::durable_task::{DurableTaskControl, DurableTaskLifecycle as _};

use super::fixture::{Case, exercise};

#[tokio::test]
async fn heavy_usage_and_age_never_refuse_resume() {
    exercise(unbounded).await;
}

async fn unbounded(case: &Case) {
    let tasks = &case.tasks;
    let accepted = tasks
        .bind(case.run(), &case.plan("unbounded-goals", 2))
        .await
        .expect("initial goals");
    let source = case.assigned_source().await;
    let third = tasks
        .bind(case.run(), &Case::source_plan(source, "third-goal", 1))
        .await
        .expect("third independent goal");
    let all = accepted.items.into_iter().chain(third.items);
    for (binding, resource) in all.zip(["running", "counts", "age"]) {
        resumes(
            case,
            binding
                .durable_task_id
                .as_ref()
                .expect("accepted goal owns a task"),
            resource,
        )
        .await;
    }
}

async fn resumes(case: &Case, task: &Uuid7, resource: &str) {
    let (tasks, scope) = (&case.tasks, &case.scope);
    let initial = tasks.read(scope, task).await.expect("accepted goal");
    tasks
        .control(
            scope,
            task,
            &initial.etag(),
            initial.context.generation,
            DurableTaskControl::Pause,
        )
        .await
        .expect("pause before heavy usage");
    // A thousand running hours, ten thousand of every counter, or a year of age.
    sqlx::query(
        "UPDATE fleet.durable_tasks SET used_model_nanos = 50, \
         used_running_nanos = CASE WHEN $2 = 'running' THEN 3600000000000000 ELSE 10 END, \
         used_runs = CASE WHEN $2 = 'counts' THEN 10000 ELSE used_runs END, \
         used_publications = CASE WHEN $2 = 'counts' THEN 10000 ELSE used_publications END, \
         used_decision_calls = CASE WHEN $2 = 'counts' THEN 10000 ELSE used_decision_calls END, \
         created_at = CASE WHEN $2 = 'age' THEN created_at - interval '365 days' ELSE created_at END \
         WHERE id = $1",
    )
    .bind(task)
    .bind(resource)
    .execute(
        &mut *case
            .held
            .fixtures
            .database
            .acquire()
            .await
            .expect("usage connection"),
    )
    .await
    .expect("retained cumulative usage");
    let before = tasks
        .read(scope, task)
        .await
        .expect("saved paused snapshot");
    assert_eq!(before.context.state, DurableTaskState::Paused);
    let resumed = tasks
        .control(
            scope,
            task,
            &before.etag(),
            before.context.generation,
            DurableTaskControl::Resume,
        )
        .await
        .expect("resume admits heavily used and old work");
    assert!(
        !resumed.context.state.is_terminal() && resumed.context.state != DurableTaskState::Paused,
        "{resource}: resumed into {:?}",
        resumed.context.state
    );
    assert_eq!(
        resumed.context.usage, before.context.usage,
        "{resource}: resuming keeps every measured counter"
    );
}
