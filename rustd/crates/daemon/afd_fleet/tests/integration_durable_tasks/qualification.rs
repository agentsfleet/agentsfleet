//! Invalid bindings leave no partial task, receipt or continuation.

use af_core::error_code::{self, ErrorCode};
use af_wire::durable_task::DurableTaskLimits;
use afd_fleet::durable_task::{DurableTaskLifecycle as _, PreparedPlan};
use afd_turns::Producer;

use super::fixture::{Case, GOALS, exercise};

#[tokio::test]
async fn only_current_assigned_human_intent_can_allocate_work() {
    exercise(source_authority).await;
}

async fn source_authority(case: &Case) {
    let tasks = &case.tasks;
    let missing = Case::source_plan(
        afd_db::test_util::mint_id(),
        "missing",
        1,
        DurableTaskLimits::default(),
    );
    refused(case, &missing, error_code::DURABLE_TASK_NOT_FOUND).await;
    let human = afd_turns::view::steer_actor("native_durable_task_owner");
    let source = case.source(Producer::Steer, &human).await;
    let unassigned = Case::source_plan(
        source.clone(),
        "unassigned",
        2,
        DurableTaskLimits::default(),
    );
    refused(case, &unassigned, error_code::DURABLE_TASK_STALE_STATE).await;
    for (producer, actor) in [
        (Producer::Webhook, human.as_str()),
        (Producer::Steer, "service:automation"),
        (Producer::Steer, afd_turns::view::ACTOR_MACHINE),
    ] {
        let source = case.source(producer, actor).await;
        case.assign(&source).await;
        let plan = Case::source_plan(source, "not-human-intent", 2, DurableTaskLimits::default());
        refused(case, &plan, error_code::DURABLE_TASK_INPUT_AMBIGUOUS).await;
    }
    case.assign(&source).await;
    let bound = tasks
        .bind(case.run(), &unassigned)
        .await
        .expect("assigned human intent remains usable");
    assert_eq!(
        (bound.items.len(), bound.replayed, case.counts().await),
        (2, false, (2, 2, 7))
    );
    let replay = tasks
        .bind(case.run(), &unassigned)
        .await
        .expect("stable source replay");
    assert_eq!(replay.items, bound.items);
    assert!(replay.replayed);
}

async fn refused(case: &Case, plan: &PreparedPlan, expected: ErrorCode) {
    let (tasks, scope) = (&case.tasks, &case.scope);
    let before = case.counts().await;
    let refusal = tasks
        .bind(case.run(), plan)
        .await
        .expect_err("native qualification rejects this complete plan");
    assert_eq!(refusal.code(), expected);
    assert!(
        !refusal.detail().contains(GOALS[0]),
        "public diagnostics contain no objective text"
    );
    assert_eq!(
        case.counts().await,
        before,
        "every rejected interpretation rolls back completely"
    );
    let page = tasks
        .list(scope, None, 16)
        .await
        .expect("unfinished work read");
    assert_eq!(page.items, Vec::new(), "no work survives refusal");
    assert!(!page.more);
}

#[tokio::test]
async fn a_current_run_without_durable_capability_cannot_allocate_work() {
    exercise(async |case| {
        let plan = case.plan("capability", 1);
        super::fixture::durable_task_capability(&case.held, false).await;
        refused(case, &plan, error_code::RUN_STALE_FENCING_TOKEN).await;
        super::fixture::durable_task_capability(&case.held, true).await;
        case.tasks
            .bind(case.run(), &plan)
            .await
            .expect("the same current run binds after advertising protocol support");
    })
    .await;
}
