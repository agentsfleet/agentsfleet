//! Statement and pool-checkout cost of durable-task acceptance and version publishing.

use std::time::Duration;

use af_core::id::Uuid7;
use af_observability::metrics::declared::database;
use af_observability::metrics::label::database::{AcquireOutcome, PoolRole};
use af_observability::semconv::{LABEL_OUTCOME, LABEL_ROLE};
use af_observability::test_util::Capture;
use af_wire::durable_task::{DurableTaskBindingItem, DurableTaskBindingsInput};
use afd_bus::{Received, Subject};
use afd_db::test_util::statements::{Window, counted_database};
use afd_fleet::durable_task::DurableTaskLifecycle as _;

use super::fixture::Case;
use super::task_tools::valid;

fn api_acquires(metrics: &Capture) -> u64 {
    metrics.histogram_count(
        database::POOL_ACQUIRE_DURATION.wire_name(),
        &[
            (LABEL_ROLE, PoolRole::Api.as_str()),
            (LABEL_OUTCOME, AcquireOutcome::Acquired.as_str()),
        ],
    )
}

async fn next_task_changed(tail: &mut afd_bus::Subscription) -> (String, u64) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(Received::Message(message)) = tail.recv().await {
                let frame: serde_json::Value =
                    serde_json::from_str(&message.payload).expect("tail frame json");
                if frame.get("kind").and_then(serde_json::Value::as_str)
                    == Some("durable_task_changed")
                {
                    let id = frame
                        .get("durable_task_id")
                        .and_then(serde_json::Value::as_str)
                        .expect("durable_task_id")
                        .to_owned();
                    let version = frame
                        .get("resource_version")
                        .and_then(serde_json::Value::as_u64)
                        .expect("resource_version");
                    return (id, version);
                }
            }
        }
    })
    .await
    .expect("durable_task_changed reaches subscriber")
}

async fn bind_fresh_and_replay(
    case: &Case,
    owner: &afd_db::Db,
    metrics: &Capture,
    tail: &mut afd_bus::Subscription,
) -> Uuid7 {
    let plan = case.plan("accept-cost-fresh", 1);
    let acq_before = api_acquires(metrics);
    let window = Window::open(owner).await;
    let fresh = case
        .tasks
        .bind(case.run(), &plan)
        .await
        .expect("fresh bind succeeds");
    let fresh_ran = window.close().await;
    let fresh_acquires = api_acquires(metrics) - acq_before;

    assert!(!fresh.replayed);
    let task_id = fresh
        .items
        .first()
        .and_then(|item| item.durable_task_id.as_ref())
        .expect("fresh task id")
        .clone();
    assert_eq!(next_task_changed(tail).await, (task_id.to_string(), 1));
    assert_eq!(fresh_ran.calls_containing("runner.checkpoints"), 0);
    assert_eq!(fresh_ran.total(), 14, "{:?}", fresh_ran.statements());
    assert_eq!(fresh_acquires, 5);

    let acq_before = api_acquires(metrics);
    let window = Window::open(owner).await;
    let replayed = case
        .tasks
        .bind(case.run(), &plan)
        .await
        .expect("replay bind succeeds");
    let replay_ran = window.close().await;
    let replay_acquires = api_acquires(metrics) - acq_before;
    assert!(replayed.replayed);
    assert_eq!(replayed.items, fresh.items);
    assert_eq!(replay_ran.calls_containing("runner.checkpoints"), 0);
    assert_eq!(replay_ran.total(), 3, "{:?}", replay_ran.statements());
    assert_eq!(replay_acquires, 1);
    task_id
}

async fn steer_once(
    case: &Case,
    owner: &afd_db::Db,
    metrics: &Capture,
    task_id: &Uuid7,
    text: &str,
) -> (u64, u64, u64) {
    let steer_source = case.assigned_source().await;
    let steer_input = DurableTaskBindingsInput {
        fencing_token: case.run().fencing_token,
        source_turn_id: steer_source.to_string(),
        operation_id: afd_db::test_util::mint_id().to_string(),
        items: vec![DurableTaskBindingItem::Steer {
            durable_task_id: task_id.to_string(),
            text: text.to_owned(),
        }],
    };
    let acq_before = api_acquires(metrics);
    let window = Window::open(owner).await;
    let steered = case
        .tasks
        .interpret(case.run(), &valid(steer_input))
        .await
        .expect("steer accept succeeds");
    let ran = window.close().await;
    let acquires = api_acquires(metrics) - acq_before;
    assert!(!steered.replayed);
    (
        acquires,
        ran.total(),
        ran.calls_containing("runner.checkpoints"),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_durable_task_accept_publishes_version_without_follow_up_read() {
    let metrics = Capture::install();
    let (lane, owner) = counted_database().await;
    let case = Case::create(&lane).await;
    let mut tail = case
        .held
        .fixtures
        .bus()
        .subscribe(&Subject::ThreadItems(case.scope.fleet_id.clone()))
        .await
        .expect("tail subscribes");

    let task_id = bind_fresh_and_replay(&case, &owner, &metrics, &mut tail).await;
    let (first_acquires, first_sql, first_reads) = steer_once(
        &case,
        &owner,
        &metrics,
        &task_id,
        "focus on the regression test first",
    )
    .await;
    assert_eq!(next_task_changed(&mut tail).await, (task_id.to_string(), 2));
    assert_eq!((first_reads, first_sql, first_acquires), (0, 14, 5));

    // A second steer bumps resource_version to 3 without any follow-up read.
    let (second_acquires, second_sql, second_reads) = steer_once(
        &case,
        &owner,
        &metrics,
        &task_id,
        "also keep the test fixture isolated",
    )
    .await;
    assert_eq!(next_task_changed(&mut tail).await, (task_id.to_string(), 3));
    assert_eq!((second_reads, second_sql, second_acquires), (0, 14, 5));

    let stored_version = case
        .tasks
        .read(&case.scope, &task_id)
        .await
        .expect("task readable")
        .resource_version;
    assert_eq!(stored_version, 3);

    owner.close().await;
    case.held.fixtures.cleanup().await;
    lane.cleanup().await;
}

fn pr_target_plan(source: Uuid7, digest: &str) -> afd_fleet::durable_task::PreparedPlan {
    let target = serde_json::json!({
        "kind": "existing_pr",
        "repository": "agentsfleet/probe",
        "repository_id": 1001,
        "installation_id": 2002,
        "number": 42,
        "url": "https://github.com/agentsfleet/probe/pull/42",
        "branch": "fix/title",
        "base": "main",
        "head": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "tree": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
    })
    .to_string();
    let item = afd_fleet::durable_task::PreparedDurableTask::from_parts(
        "Repair PR 42".to_owned(),
        "Repair PR 42".to_owned(),
        super::fixture::questions(),
        af_core::etag::sha256_hex(b"Repair PR 42"),
        target,
    );
    afd_fleet::durable_task::PreparedPlan::from_parts(source, digest.to_owned(), vec![item])
}

async fn bind_webhook_target(case: &Case, digest: &str) -> Uuid7 {
    let src = case
        .source(afd_turns::Producer::Webhook, "webhook:github")
        .await;
    case.assign(&src).await;
    case.tasks
        .bind(case.run(), &pr_target_plan(src, digest))
        .await
        .expect("webhook task binds")
        .items
        .first()
        .and_then(|item| item.durable_task_id.as_ref())
        .expect("created task id")
        .clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_durable_task_accept_deduped_event_target_publishes_version_without_read() {
    let (lane, owner) = counted_database().await;
    let case = Case::create(&lane).await;
    let mut tail = case
        .held
        .fixtures
        .bus()
        .subscribe(&Subject::ThreadItems(case.scope.fleet_id.clone()))
        .await
        .expect("tail subscribes");

    let task_id = bind_webhook_target(&case, "webhook-first").await;
    assert_eq!(next_task_changed(&mut tail).await, (task_id.to_string(), 1));

    let dup_src = case
        .source(afd_turns::Producer::Webhook, "webhook:github")
        .await;
    case.assign(&dup_src).await;
    let window = Window::open(&owner).await;
    let deduped = case
        .tasks
        .bind(case.run(), &pr_target_plan(dup_src, "webhook-dup"))
        .await
        .expect("duplicate webhook target dedupes cleanly");
    let ran = window.close().await;
    assert_eq!(
        deduped
            .items
            .first()
            .and_then(|item| item.durable_task_id.as_ref()),
        Some(&task_id)
    );
    assert_eq!(ran.calls_containing("runner.checkpoints"), 0);
    assert_eq!(next_task_changed(&mut tail).await, (task_id.to_string(), 1));

    owner.close().await;
    case.held.fixtures.cleanup().await;
    lane.cleanup().await;
}
