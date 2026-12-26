//! Invalid bindings leave no partial task, receipt or continuation.

use af_core::error_code::{self, ErrorCode};
use af_core::etag::sha256_hex;
use afd_fleet::durable_task::{DurableTaskLifecycle as _, PreparedDurableTask, PreparedPlan};
use afd_turns::Producer;
use serde_json::json;

use super::fixture::{Case, GOALS, exercise, questions};

#[tokio::test]
async fn only_current_assigned_human_intent_can_allocate_work() {
    exercise(source_authority).await;
}

async fn source_authority(case: &Case) {
    let tasks = &case.tasks;
    let missing = Case::source_plan(afd_db::test_util::mint_id(), "missing", 1);
    refused(case, &missing, error_code::DURABLE_TASK_NOT_FOUND).await;
    let human = afd_turns::view::steer_actor("native_durable_task_owner");
    let source = case.source(Producer::Steer, &human).await;
    let unassigned = Case::source_plan(source.clone(), "unassigned", 2);
    refused(case, &unassigned, error_code::DURABLE_TASK_STALE_STATE).await;
    for (producer, actor) in [
        (Producer::Steer, "service:automation"),
        (Producer::Steer, afd_turns::view::ACTOR_MACHINE),
    ] {
        let source = case.source(producer, actor).await;
        case.assign(&source).await;
        let plan = Case::source_plan(source, "not-human-intent", 2);
        refused(case, &plan, error_code::DURABLE_TASK_INPUT_AMBIGUOUS).await;
    }
    case.assign(&source).await;
    let bound = tasks
        .bind(case.run(), &unassigned)
        .await
        .expect("assigned human intent remains usable");
    assert_eq!(
        (bound.items.len(), bound.replayed, case.counts().await),
        (2, false, (2, 2, 6))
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

#[tokio::test]
async fn test_integration_webhook_turn_starts_durable_task() {
    exercise(async |case| {
        for (idx, (producer, actor)) in [
            (Producer::Webhook, "webhook:sentry"),
            (Producer::WebhookApp, "github-app"),
            (Producer::ScheduleFire, "schedule"),
        ]
        .into_iter()
        .enumerate()
        {
            let source = case.source(producer, actor).await;
            case.assign(&source).await;
            let plan = Case::source_plan(source, &format!("event-task-{idx}"), 1);
            let bound = case
                .tasks
                .bind(case.run(), &plan)
                .await
                .expect("automated event turns admit durable tasks without UZ-DT-007");
            assert_eq!(bound.items.len(), 1);
            assert!(
                bound
                    .items
                    .first()
                    .and_then(|item| item.durable_task_id.as_ref())
                    .is_some()
            );
        }
    })
    .await;
}

#[tokio::test]
async fn test_integration_duplicate_pr_event_does_not_fork_task() {
    exercise(async |case| {
        let target_json = json!({
            "repository": "agentsfleet/linkwarden",
            "repository_id": 42,
            "installation_id": 9,
            "number": 77,
            "branch": "fix/cart",
            "base": "main",
            "head": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "tree": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "url": "https://github.com/agentsfleet/linkwarden/pull/77"
        })
        .to_string();
        let make_plan = |source, digest: &str| {
            let item = PreparedDurableTask::from_parts(
                "Repair PR 77".to_owned(),
                "Keep PR 77 green".to_owned(),
                questions(),
                sha256_hex(b"Repair PR 77"),
                target_json.clone(),
            );
            PreparedPlan::from_parts(source, digest.to_owned(), vec![item])
        };

        let first_src = case.source(Producer::WebhookApp, "github-app").await;
        case.assign(&first_src).await;
        let first = case
            .tasks
            .bind(case.run(), &make_plan(first_src, "pr-77-event-1"))
            .await
            .expect("first PR webhook starts task");
        let first_task_id = first
            .items
            .first()
            .and_then(|item| item.durable_task_id.clone())
            .expect("first task created");

        let second_src = case.source(Producer::WebhookApp, "github-app").await;
        case.assign(&second_src).await;
        let second = case
            .tasks
            .bind(case.run(), &make_plan(second_src, "pr-77-event-2"))
            .await
            .expect("duplicate PR webhook reuses active task");
        assert_eq!(
            second
                .items
                .first()
                .and_then(|item| item.durable_task_id.as_ref()),
            Some(&first_task_id),
            "duplicate PR event must reuse the active task rather than forking a second"
        );
        let (task_count, _item_count, _msg_count) = case.counts().await;
        assert_eq!(task_count, 1, "only one durable task row exists for PR 77");
    })
    .await;
}
