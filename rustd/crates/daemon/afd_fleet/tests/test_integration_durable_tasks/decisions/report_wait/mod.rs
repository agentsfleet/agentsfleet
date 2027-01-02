//! Check completion between a paid WAIT decision and report preparation must not strand work.
use super::{
    super::{
        fixture::{Case, exercise, id},
        report_settlement,
    },
    checkpoint,
    fixture::Decisions,
    github_authority, publication_refusal,
};
use af_wire::durable_task::{
    CheckpointMode, DecisionDurableTaskVersion, DurableTaskReport, DurableTaskState,
};
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTasks};
use afd_fleet::test_util::github::Server;
use serde_json::Value;
use std::sync::Arc;

mod aggregation;
mod authority;
mod blocked;
mod recheck;
mod support;
pub(super) use support::completed;
mod wake;
use support::{Observation, checkpoint_row, completion, continuing, counts, decision, observe};

#[tokio::test]
async fn checks_finishing_after_paid_wait_requeue_once_for_success_and_failure() {
    for observation in [Observation::Success, Observation::Failure] {
        exercise(async |case| {
            Box::pin(scenario(case, observation, false, DurableTaskState::Ready)).await;
        })
        .await;
    }
}

#[tokio::test]
async fn pending_or_missing_checks_preserve_paid_wait_and_checkpoint() {
    for observation in [Observation::Pending, Observation::Missing] {
        exercise(async |case| {
            Box::pin(scenario(
                case,
                observation,
                false,
                DurableTaskState::Waiting,
            ))
            .await;
        })
        .await;
    }
}

#[tokio::test]
async fn finished_checks_cannot_bypass_head_open_or_checkpoint_guards() {
    for (observation, invalid_checkpoint) in [
        (Observation::ChangedHead, false),
        (Observation::Closed, false),
        (Observation::Success, true),
    ] {
        exercise(async |case| {
            Box::pin(scenario(
                case,
                observation,
                invalid_checkpoint,
                DurableTaskState::Blocked,
            ))
            .await;
        })
        .await;
    }
}

async fn scenario(
    case: &Case,
    observation: Observation,
    invalid_checkpoint: bool,
    expected: DurableTaskState,
) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let server = Server::start(vec![]).await;
    let tasks = github_authority::tasks(&fixture, &server).await;
    // Reuse the accepted native PR/workflow fixture; publication itself is not performed.
    let _target = publication_refusal::prepared(case, task.clone()).await;
    let (checkpoint, saved) = capture(&fixture, &task).await;
    let mut semantic = decision(&fixture, task.clone(), &checkpoint).await;
    assert_eq!(
        fixture.counts().await,
        (1, 1, 1),
        "WAIT decision is already paid"
    );
    if invalid_checkpoint {
        semantic.checkpoint_id = Some(afd_db::test_util::mint_id().into());
    }
    // These responses become available only after the WAIT receipt committed.
    observe(&server, observation);
    if expected == DurableTaskState::Waiting {
        // The read after the wait is armed sees the same checks.
        observe(&server, observation);
    }
    settle(&fixture, &tasks, semantic, expected, &checkpoint, &saved).await;
    server.finish().await;
    fixture.model.finish().await.expect("model cleanup");
}

async fn capture(fixture: &Decisions<'_>, task: &DecisionDurableTaskVersion) -> (String, Value) {
    let case = fixture.case;
    let storage = checkpoint::storage(fixture);
    let plan = storage
        .plan_checkpoint(
            case.run(),
            &checkpoint::valid(checkpoint::input(
                task,
                case,
                CheckpointMode::RetainBase,
                None,
                &"0".repeat(40),
            )),
        )
        .await
        .expect("real checkpoint allocation");
    let base = checkpoint::complete(&storage, case, task, &plan).await;
    let plan = storage
        .plan_checkpoint(
            case.run(),
            &checkpoint::valid(checkpoint::input(
                task,
                case,
                CheckpointMode::Incremental,
                base.base_id,
                &"0".repeat(40),
            )),
        )
        .await
        .expect("incremental recovery allocation");
    let plan = checkpoint::complete(&storage, case, task, &plan).await;
    let saved = checkpoint_row(case, &id(&plan.checkpoint_id)).await;
    (plan.checkpoint_id, saved)
}

async fn settle(
    fixture: &Decisions<'_>,
    tasks: &DurableTasks,
    semantic: DurableTaskReport,
    expected: DurableTaskState,
    checkpoint: &str,
    saved: &Value,
) {
    let case = fixture.case;
    let task = semantic.durable_task.clone();
    let durable_task_id = id(&task.durable_task_id);
    let report = report_settlement::request(case, Some(semantic));
    let mut plane = case.held.fixtures.plane();
    plane.durable_task_reports = Some(Arc::new(tasks.clone()));
    let now = af_core::clock::after(case.held.now, crate::report_seed::SLICE);
    plane
        .report_with(
            &case.held.runner,
            &report,
            now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("ordinary report settlement");
    let snapshot = tasks
        .read(&case.scope, &durable_task_id)
        .await
        .expect("settled task");
    support::assert_state(&snapshot, expected, checkpoint);
    let after = counts(case, &durable_task_id).await;
    support::assert_counts(after, expected);
    assert_eq!(checkpoint_row(case, &id(checkpoint)).await, *saved);
    plane
        .report_with(
            &case.held.runner,
            &report,
            now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("duplicate report replay");
    assert_eq!(
        tasks
            .read(&case.scope, &durable_task_id)
            .await
            .expect("stable task"),
        snapshot
    );
    assert_eq!(counts(case, &durable_task_id).await, after);
    assert_eq!(
        fixture.counts().await,
        (1, 1, 1),
        "replay creates no decision call or charge"
    );
}

// Value: protects=a completion can only name the current recovery point;
// fails_when=the report can substitute another checkpoint after capture;
// seam=real checkpoint publication and paid report settlement in Postgres.
#[tokio::test]
async fn completion_rejects_a_replaced_save() {
    exercise(async |case| {
        let fixture = Decisions::create(case).await;
        let task = fixture.bind_goal().await;
        let server = Server::start(vec![]).await;
        let tasks = github_authority::tasks(&fixture, &server).await;
        let _target = publication_refusal::prepared(case, task.clone()).await;
        let (prior, row) = capture(&fixture, &task).await;
        let (checkpoint, saved) = support::replace_save(&fixture, &task, &prior, &row).await;
        let mut semantic = completion(&fixture, task).await;
        support::observe_checks(&server, Observation::Success);
        support::empty_status(&server, &"0".repeat(40));
        support::pull(&server, Observation::Success);
        semantic.checkpoint_id = Some(prior);
        Box::pin(support::assert_completion(
            case,
            &tasks,
            semantic,
            DurableTaskState::Blocked,
            None,
        ))
        .await;
        assert_eq!(checkpoint_row(case, &id(&checkpoint)).await, saved);
        server.finish().await;
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}

// Value: protects=a green model score cannot conceal a failing, missing or
// stale pull request check; fails_when=settlement trusts the model alone;
// seam=the real report transaction, paid decision and GitHub transport.
#[tokio::test]
async fn completion_requires_current_pull_request_evidence() {
    use DurableTaskState::{Blocked, Done, Waiting};
    let failed = Some("validation_failed");
    let missing = Some("validation_missing");
    let pending = Some("validation_pending");
    for (observation, legacy, expected, reason) in [
        (Observation::Failure, "success", Blocked, failed),
        (Observation::Missing, "missing", Blocked, missing),
        (Observation::ChangedHead, "missing", Blocked, None),
        (Observation::Closed, "missing", Blocked, None),
        (Observation::Success, "failure", Blocked, failed),
        (Observation::Pending, "success", Waiting, pending),
        (Observation::Success, "success", Done, None),
    ] {
        exercise(async |case| {
            let fixture = Decisions::create(case).await;
            let task = fixture.bind_goal().await;
            let server = Server::start(vec![]).await;
            let tasks = github_authority::tasks(&fixture, &server).await;
            let _target = publication_refusal::prepared(case, task.clone()).await;
            let (checkpoint, _) = capture(&fixture, &task).await;
            let mut semantic = completion(&fixture, task).await;
            semantic.checkpoint_id = Some(checkpoint);
            support::observe_checks(&server, observation);
            if matches!(observation, Observation::Missing) {
                support::empty_status(&server, &"0".repeat(40));
            }
            if legacy != "missing" {
                let head = "0".repeat(40);
                server.push(serde_json::json!({
                    "fixture_request":{"method":"GET", "path":format!("/repos/example/linkwarden/commits/{head}/status")},
                    "response":{"sha":head, "state":legacy, "total_count":1, "statuses":[{"id":102,"context":"legacy","state":legacy}]}
                }));
            }
            if expected == Done {
                support::pull(&server, observation);
            } else if expected == Waiting {
                observe(&server, observation);
            }
            Box::pin(support::assert_completion(case, &tasks, semantic, expected, reason)).await;
            server.finish().await;
            fixture.model.finish().await.expect("model cleanup");
        })
        .await;
    }
}

// Value: protects=a paid CONTINUE from the task's saved checkpoint queues
// exactly one continuation at the next generation; fails_when=a continuation
// with current evidence blocks, or queues twice on replay; why_new=the
// continue arm of settlement had no case; seam=the production report over live
// Postgres, a real committed checkpoint.
#[tokio::test]
async fn a_paid_continue_from_its_checkpoint_queues_one_continuation() {
    exercise(async |case| {
        let fixture = Decisions::create(case).await;
        let task = fixture.bind_goal().await;
        let server = Server::start(vec![]).await;
        let tasks = github_authority::tasks(&fixture, &server).await;
        let _target = publication_refusal::prepared(case, task.clone()).await;
        let (checkpoint, saved) = capture(&fixture, &task).await;
        let semantic = continuing(&fixture, task, &checkpoint).await;
        Box::pin(settle(
            &fixture,
            &tasks,
            semantic,
            DurableTaskState::Ready,
            &checkpoint,
            &saved,
        ))
        .await;
        // A continuation reads no check, so the App exchange is never reached.
        drop(server);
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}

// Value: protects=a WAIT with no bound pull request has no head to wait on,
// so it arms nothing and blocks instead of waiting forever; fails_when=an
// API-only WAIT arms a wait or settles as ready; seam=the production report
// over live Postgres, an API-only task.
#[tokio::test]
async fn a_wait_without_a_pull_request_blocks_and_arms_nothing() {
    exercise(async |case| {
        let fixture = Decisions::create(case).await;
        let task = fixture.bind_api_only_goal().await;
        // No checkpoint can be allocated for an API-only task, and the report
        // refuses the WAIT before it reads one, so any id stands in.
        let checkpoint = afd_db::test_util::mint_id().to_string();
        let semantic = decision(&fixture, task.clone(), &checkpoint).await;
        let durable_task_id = id(&semantic.durable_task.durable_task_id);
        assert_eq!(
            completed(case, &fixture.tasks, semantic).await,
            DurableTaskState::Blocked
        );
        assert_eq!(
            counts(case, &durable_task_id).await.2,
            0,
            "no wait is armed"
        );
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}
