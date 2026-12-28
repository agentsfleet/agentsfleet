//! Statement and pool-checkout cost of durable-task acceptance and version publishing.

use std::time::Duration;

use af_core::id::Uuid7;
use af_wire::durable_task::{
    DurableTaskBindingItem, DurableTaskBindingsInput, DurableTaskInputsQuery,
};
use afd_bus::{Received, Subject};
use afd_db::test_util::statements::{Window, counted_database, transactions_begun};
use afd_fleet::durable_task::DurableTaskLifecycle as _;

use super::fixture::Case;
use super::task_tools::{statement, task_start, valid};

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
    tail: &mut afd_bus::Subscription,
) -> Uuid7 {
    let pool = &case.held.fixtures.database;
    let plan = case.plan("accept-cost-fresh", 1);
    let acq_before = pool.acquires();
    let window = Window::open(owner).await;
    let fresh = case
        .tasks
        .bind(case.run(), &plan)
        .await
        .expect("fresh bind succeeds");
    let fresh_ran = window.close().await;
    let fresh_acquires = pool.acquires() - acq_before;

    assert!(!fresh.replayed);
    let task_id = fresh
        .items
        .first()
        .and_then(|item| item.durable_task_id.as_ref())
        .expect("fresh task id")
        .clone();
    assert_eq!(next_task_changed(tail).await, (task_id.to_string(), 1));
    assert_eq!(fresh_ran.calls_containing("runner.checkpoints"), 0);
    // 14 -> 12 SQL, 5 -> 4 acquires (folded run_scope + projected execution_deadline).
    assert_eq!(fresh_ran.total(), 12, "{:?}", fresh_ran.statements());
    assert_eq!(fresh_acquires, 4);

    let acq_before = pool.acquires();
    let window = Window::open(owner).await;
    let replayed = case
        .tasks
        .bind(case.run(), &plan)
        .await
        .expect("replay bind succeeds");
    let replay_ran = window.close().await;
    let replay_acquires = pool.acquires() - acq_before;
    assert!(replayed.replayed);
    assert_eq!(replayed.items, fresh.items);
    assert_eq!(replay_ran.calls_containing("runner.checkpoints"), 0);
    // 3 -> 2 SQL (projected execution_deadline on replay_run).
    assert_eq!(replay_ran.total(), 2, "{:?}", replay_ran.statements());
    assert_eq!(replay_acquires, 1);
    task_id
}

async fn steer_once(
    case: &Case,
    owner: &afd_db::Db,
    task_id: &Uuid7,
    text: &str,
) -> (u64, u64, u64) {
    let pool = &case.held.fixtures.database;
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
    let acq_before = pool.acquires();
    let window = Window::open(owner).await;
    let steered = case
        .tasks
        .interpret(case.run(), &valid(steer_input))
        .await
        .expect("steer accept succeeds");
    let ran = window.close().await;
    let acquires = pool.acquires() - acq_before;
    assert!(!steered.replayed);
    (
        acquires,
        ran.total(),
        ran.calls_containing("runner.checkpoints"),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_durable_task_accept_publishes_version_without_follow_up_read() {
    let (lane, owner) = counted_database().await;
    let case = Case::create(&lane).await;
    let mut tail = case
        .held
        .fixtures
        .bus()
        .subscribe(&Subject::ThreadItems(case.scope.fleet_id.clone()))
        .await
        .expect("tail subscribes");

    let task_id = bind_fresh_and_replay(&case, &owner, &mut tail).await;
    let (first_acquires, first_sql, first_reads) = steer_once(
        &case,
        &owner,
        &task_id,
        "focus on the regression test first",
    )
    .await;
    assert_eq!(next_task_changed(&mut tail).await, (task_id.to_string(), 2));
    // 14 -> 11 SQL, 5 -> 3 acquires (-3 SQL, -2 tx control = -5 wire RTs, -2 acquires).
    assert_eq!((first_reads, first_sql, first_acquires), (0, 11, 3));

    // A second steer bumps resource_version to 3 without any follow-up read.
    let (second_acquires, second_sql, second_reads) = steer_once(
        &case,
        &owner,
        &task_id,
        "also keep the test fixture isolated",
    )
    .await;
    assert_eq!(next_task_changed(&mut tail).await, (task_id.to_string(), 3));
    assert_eq!((second_reads, second_sql, second_acquires), (0, 11, 3));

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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_bindings_accept_fresh_new_work_replay_and_inputs_read_cost() {
    let (lane, owner) = counted_database().await;
    let case = Case::create(&lane).await;
    let pool = &case.held.fixtures.database;

    // Stamp a non-null immutable execution deadline on the run so projected
    // deadline decoding is verified end-to-end across inputs::read, accept, and replay.
    let deadline = af_core::clock::after(af_core::clock::now(), Duration::from_secs(600));
    sqlx::query("UPDATE loops.runs SET durable_task_execution_deadline_at = $2 WHERE id = $1")
        .bind(case.run().run_id)
        .bind(jiff_sqlx::Timestamp::from(deadline))
        .execute(&mut *pool.acquire().await.expect("db"))
        .await
        .expect("stamp execution deadline");

    // inputs::read on a chat run: 1 tx, 1 acquire, 0 standalone execution_deadline queries.
    let query = garde::Unvalidated::new(DurableTaskInputsQuery {
        fencing_token: case.run().fencing_token,
        limit: 10,
        starting_after: None,
        after_input_sequence: None,
    })
    .validate()
    .expect("valid inputs query");
    let acq_before = pool.acquires();
    let tx_before = transactions_begun(&owner).await;
    let window = Window::open(&owner).await;
    let chat_inputs = case
        .tasks
        .inputs(case.run(), &query)
        .await
        .expect("chat inputs read");
    let chat_ran = window.close().await;
    let chat_acquires = pool.acquires() - acq_before;
    let chat_tx = transactions_begun(&owner).await - tx_before;
    assert_eq!(chat_inputs.execution_deadline, Some(deadline));
    assert_eq!(chat_acquires, 1);
    assert_eq!(chat_tx, 1);
    // 5 -> 2 SQL (guard::replay_run + folded chat_inputs_read.sql; -3 post-lock RTs).
    assert_eq!(chat_ran.total(), 2, "{:?}", chat_ran.statements());
    assert_eq!(
        chat_ran.calls_containing("WITH current_source AS MATERIALIZED"),
        1,
        "{:?}",
        chat_ran.statements()
    );
    assert_eq!(
        chat_ran.calls_containing("SELECT durable_task_execution_deadline_at"),
        0,
        "{:?}",
        chat_ran.statements()
    );
    assert_eq!(
        chat_ran.calls_containing("SELECT t.id, t.title, t.status AS state"),
        0,
        "{:?}",
        chat_ran.statements()
    );

    // Fresh bindings::accept (NewWork): 1 preflight tx + prepare_turns + 1 commit tx.
    let start_op = afd_db::test_util::mint_id();
    let start_input = valid(task_start(
        &case,
        &case.held.turn_id,
        &start_op,
        "Finish migration",
        "Migration completes cleanly",
        vec![statement("done")],
    ));
    let acq_before = pool.acquires();
    let tx_before = transactions_begun(&owner).await;
    let window = Window::open(&owner).await;
    let accepted = case
        .tasks
        .interpret(case.run(), &start_input)
        .await
        .expect("fresh bindings::accept succeeds");
    let fresh_ran = window.close().await;
    let fresh_acquires = pool.acquires() - acq_before;
    let fresh_tx = transactions_begun(&owner).await - tx_before;
    assert!(!accepted.replayed);
    assert_eq!(accepted.execution_deadline, Some(deadline));
    // Eliminated preflight_source tx (BEGIN + guard::run + COMMIT), guard::run_scope, and execution_deadline:
    // 16 -> 13 SQL, 6 -> 4 acquires, 3 -> 2 transactions (-5 wire RTs).
    assert_eq!(fresh_tx, 2, "{:?}", fresh_ran.statements());
    assert_eq!(fresh_acquires, 4, "{:?}", fresh_ran.statements());
    assert_eq!(fresh_ran.total(), 13, "{:?}", fresh_ran.statements());

    // Replay bindings::accept: 1 tx, 1 acquire, 3 -> 2 SQL (replay_run + replay).
    let acq_before = pool.acquires();
    let tx_before = transactions_begun(&owner).await;
    let window = Window::open(&owner).await;
    let replayed = case
        .tasks
        .interpret(case.run(), &start_input)
        .await
        .expect("replay bindings::accept succeeds");
    let replay_ran = window.close().await;
    assert!(replayed.replayed);
    assert_eq!(replayed.execution_deadline, Some(deadline));
    assert_eq!(pool.acquires() - acq_before, 1);
    assert_eq!(transactions_begun(&owner).await - tx_before, 1);
    assert_eq!(replay_ran.total(), 2, "{:?}", replay_ran.statements());

    owner.close().await;
    case.held.fixtures.cleanup().await;
    lane.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_effects_reserve_and_issue_statement_cost() {
    let (lane, owner) = counted_database().await;
    let case = Case::create(&lane).await;
    let (fresh_ran, fresh_acquires, replay_ran, replay_acquires) = Box::pin(
        super::decisions::publication_transport::measure_publish_effect_cost(&case, &owner),
    )
    .await;

    // Fresh publish_effect folds cursor+insert (-2 SQL), target+available (-1 SQL),
    // retains bound_pr to drop issue_context (-1 SQL), folds issue+debit (-1 SQL),
    // folds confirm+confirmed_durable_task (-1 SQL), and drops post-confirm read (-1 SQL, -1 acquire).
    assert_eq!(
        fresh_ran.calls_containing("WITH next_ordinal AS"),
        1,
        "{:?}",
        fresh_ran.statements()
    );
    assert_eq!(
        fresh_ran.calls_containing("WITH issued AS"),
        1,
        "{:?}",
        fresh_ran.statements()
    );
    assert_eq!(
        fresh_ran.calls_containing("WITH confirmed AS"),
        1,
        "{:?}",
        fresh_ran.statements()
    );
    assert_eq!(
        fresh_ran.calls_containing("RETURNING commit_sequence AS effect_cursor"),
        0,
        "{:?}",
        fresh_ran.statements()
    );
    assert_eq!(
        fresh_ran.calls_containing("WHERE e.durable_task_id = $1 AND e.operation_id = $2"),
        1,
        "{:?}",
        fresh_ran.statements()
    );
    assert_eq!(
        fresh_ran.calls_containing("SELECT durable_task_execution_deadline_at"),
        0,
        "{:?}",
        fresh_ran.statements()
    );
    // Combined R4-1 + R4-4: 35 -> 20 SQL, 11 -> 6 acquires across full publish_effect
    // (-6 SQL / -4 acquires in Github::session_with; -2 SQL each in reserve & issue hold_authority;
    //  -1 reserve target+available, -2 issue context+debit, -2 confirm+read / -1 acquire).
    assert_eq!(fresh_acquires, 6, "{:?}", fresh_ran.statements());
    assert_eq!(fresh_ran.total(), 20, "{:?}", fresh_ran.statements());

    // Replay publish_effect runs reserve (guard::run + replay.sql) and read::one (guard::replay_run + one.sql).
    assert_eq!(replay_acquires, 2, "{:?}", replay_ran.statements());
    assert_eq!(replay_ran.total(), 4, "{:?}", replay_ran.statements());

    owner.close().await;
    case.held.fixtures.cleanup().await;
    lane.cleanup().await;
}
