//! A live chat run folds a person's message past queued task continuations,
//! while the continuations stay unsettled for their own task rows (`M265_001` Dimension 4.6).

use afd_fleet::durable_task::DurableTaskLifecycle as _;
use afd_turns::Producer;

use super::fixture::{Case, exercise};

/// A chat run is live; queued: a task's continuation, then a person's message.
/// The person's message folds into the chat run while the task continuations
/// remain unsettled for their own task rows; a task run still folds nothing.
#[tokio::test]
async fn test_integration_a_person_message_folds_past_a_task_turn() {
    exercise(assign_past_bound_continuations).await;
}

async fn assign_past_bound_continuations(case: &Case) {
    let held = &case.held;
    let actor = afd_turns::view::steer_actor("native_durable_task_owner");
    let before = case
        .source_message(Producer::Steer, &actor, "check the logs first")
        .await;
    let bound = case
        .tasks
        .bind(case.run(), &case.plan("three-goals", 3))
        .await
        .expect("the plan binds and queues its continuations");
    let after = case
        .source_message(Producer::Steer, &actor, "and the dashboard")
        .await;
    assert_eq!(
        waiting_durable_task_bound(case).await,
        3,
        "each task's continuation waits for its own task row"
    );

    // Chat run folds both person messages right past the 3 queued task continuations.
    let assigned = held
        .runs
        .assign_folds(&held.runner, &held.issued.run_id, held.fence.as_u64(), 0)
        .await
        .expect("the assignment reaches the datastore");
    let ids: Vec<&str> = assigned
        .inputs
        .iter()
        .map(|input| input.turn_id.as_ref())
        .collect();
    assert_eq!(
        ids,
        [before.as_str(), after.as_str()],
        "person messages fold past task turns into the live chat run"
    );
    assert_eq!(
        waiting_durable_task_bound(case).await,
        3,
        "the task continuations remain unsettled for their task rows"
    );

    // A durable task run still folds nothing.
    task_run_folds_nothing(case, &bound).await;
}

/// A durable task's run is assigned nothing: the fixture run takes the first
/// task, as its continuation's run would.
async fn task_run_folds_nothing(case: &Case, bound: &afd_fleet::durable_task::DurableTaskBindings) {
    let held = &case.held;
    let first = bound
        .items
        .first()
        .and_then(|item| item.durable_task_id.as_ref())
        .expect("the first goal owns a task");
    case.attach(first).await;
    assert_eq!(
        held.runs
            .assign_folds(&held.runner, &held.issued.run_id, held.fence.as_u64(), 0)
            .await
            .expect("bound task fold refusal")
            .inputs
            .len(),
        0
    );
}

/// The unsettled, unparked, task-bound messages after the run's own.
async fn waiting_durable_task_bound(case: &Case) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM loops.active_turns a WHERE a.fleet_id = $1 \
         AND a.durable_task_id IS NOT NULL \
         AND a.sequence > COALESCE( \
             (SELECT sequence FROM loops.active_turns WHERE id = $2), \
             (SELECT sequence FROM loops.done_turns WHERE id = $2) \
         )",
    )
    .bind(&case.scope.fleet_id)
    .bind(&case.held.turn_id)
    .fetch_one(
        &mut *case
            .held
            .fixtures
            .database
            .acquire()
            .await
            .expect("connection"),
    )
    .await
    .expect("the waiting messages are countable")
}
