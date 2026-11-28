//! A finished check on the exact head a durable task waits on wakes it once.
//!
//! Driven through the App ingress over live Postgres: the signature is
//! verified, the installation resolved, and the wake runs against the real
//! task row and turn ledger.

use af_core::id::Uuid7;
use af_webhook::Scheme;
use af_wire::durable_task::DurableTaskState;
use afd_db::test_util::mint_id;
use http::{Method, StatusCode};
use serde_json::json;

use super::fixture::{APP_SECRET, Fixture, Mapped, REPOSITORY};
use super::harness::send_with_headers;
use super::harness::webhook as signed;

/// The captured run's head and repository identity.
const HEAD: &str = "f1d2c3b4a5968778695a4b3c2d1e0f9a8b7c6d5e";
const REPOSITORY_ID: u64 = 65_432_109;

const EVENT_WORKFLOW_RUN: &str = "workflow_run";
const EVENT_CHECK_RUN: &str = "check_run";

/// The producer a task's queued attempt is admitted under.
const CONTINUATION: &str = "durable_task_continuation";

/// What one task's row and queue say after a delivery.
#[derive(Debug, PartialEq, Eq)]
struct Observed {
    state: String,
    generation: i64,
    wait_live: bool,
    continuations: i64,
}

impl Observed {
    fn of(state: DurableTaskState, generation: i64, wait_live: bool, continuations: i64) -> Self {
        Self {
            state: state.as_str().to_owned(),
            generation,
            wait_live,
            continuations,
        }
    }
}

async fn deliver(router: &axum::Router, event: &str, body: &str) -> StatusCode {
    let proof = signed::signature(Scheme::BodyHex, APP_SECRET, body.as_bytes());
    let headers = vec![
        (
            signed::name(Scheme::BodyHex.signature_header()),
            proof.as_str(),
        ),
        (signed::name(signed::HEADER_EVENT), event),
        (signed::name(signed::HEADER_DELIVERY), signed::DELIVERY_ID),
    ];
    send_with_headers(
        router,
        Method::POST,
        "/v1/ingress/github",
        None,
        body,
        &headers,
    )
    .await
    .status()
}

/// The captured failed run, addressed to this fixture's installation.
fn failed_run(fixture: &Fixture) -> String {
    fixture.delivery(afd_api_ingress::test_util::GITHUB_RUN_FAILURE_APP)
}

/// One failed check run on `head`, as an App sends it.
fn failed_check(fixture: &Fixture, head: &str) -> String {
    json!({
        "action": "completed",
        "check_run": {"head_sha": head, "status": "completed", "conclusion": "failure"},
        "repository": {"id": REPOSITORY_ID, "full_name": REPOSITORY},
        "installation": {"id": fixture.installation().parse::<u64>().expect("numeric installation")},
    })
    .to_string()
}

/// Seeds a task bound to a pull request in the captured repository, waiting on `head`.
async fn waiting_on(fixture: &Fixture, head: &str) -> Uuid7 {
    let (task, item) = (mint_id(), mint_id());
    let target = json!({
        "kind": "existing_pr", "repository": REPOSITORY, "repository_id": REPOSITORY_ID,
        "installation_id": fixture.installation().parse::<u64>().expect("numeric installation"),
        "number": 7, "branch": "fix-pricing", "base": "main", "head": head,
        "tree": "2".repeat(40), "url": "https://github.com/example/platform/pull/7",
        "workflows": [],
    });
    let mut connection = fixture.database.acquire().await.expect("seed connection");
    let mut transaction = sqlx::Acquire::begin(&mut *connection)
        .await
        .expect("seed transaction");
    sqlx::query(include_str!(
        "../integration_fleet_durable_tasks/fixtures/seed_item.sql"
    ))
    .bind(&item)
    .bind(&fixture.fleet)
    .bind(&fixture.workspace)
    .bind(mint_id())
    .bind(0_i32)
    .bind(&task)
    .execute(&mut *transaction)
    .await
    .expect("the task's item seeds");
    sqlx::query(include_str!("fixtures/seed_waiting_task.sql"))
        .bind(&task)
        .bind(&fixture.fleet)
        .bind(&item)
        .bind(target.to_string())
        .bind(DurableTaskState::Waiting.as_str())
        .bind(mint_id())
        .bind(head)
        .execute(&mut *transaction)
        .await
        .expect("the waiting task seeds");
    transaction.commit().await.expect("the task seed commits");
    task
}

async fn observe(fixture: &Fixture, task: &Uuid7) -> Observed {
    let mut connection = fixture.database.acquire().await.expect("observer");
    let (state, generation, wait_live, continuations) = sqlx::query_as(
        "SELECT t.status, t.generation, \
                (t.wait_sequence IS NOT NULL AND t.wait_cancelled_at IS NULL), \
                (SELECT count(*) FROM thread.turns a WHERE a.durable_task_id = t.id \
                   AND a.producer = $2 AND a.durable_task_generation = t.generation) \
         FROM fleet.durable_tasks t WHERE t.id = $1",
    )
    .bind(task)
    .bind(CONTINUATION)
    .fetch_one(&mut *connection)
    .await
    .expect("the task reads");
    Observed {
        state,
        generation,
        wait_live,
        continuations,
    }
}

/// Puts the task back on a live wait on the same head, as a run that waited
/// again without pushing would.
async fn wait_again(fixture: &Fixture, task: &Uuid7) {
    let mut connection = fixture.database.acquire().await.expect("re-arm connection");
    sqlx::query(
        "UPDATE fleet.durable_tasks SET status = $2, wait_sequence = wait_sequence + 1, \
         wait_owner_run_id = $3, wait_cancelled_at = NULL WHERE id = $1",
    )
    .bind(task)
    .bind(DurableTaskState::Waiting.as_str())
    .bind(mint_id())
    .execute(&mut *connection)
    .await
    .expect("the wait re-arms");
}

// Value: protects=a finished check on the waited head cancels the wait and
// queues the next attempt, for a workflow run and a check run alike;
// fails_when=nothing wakes a waiting task when its checks finish;
// seam=the signed App ingress over live Postgres.
#[tokio::test]
#[ignore = "needs live Postgres and NATS: make test-integration-rustd"]
async fn a_failing_check_on_the_waited_head_wakes_the_task() {
    for event in [EVENT_WORKFLOW_RUN, EVENT_CHECK_RUN] {
        let fixture = Fixture::create().await;
        fixture.seed(Mapped::ToWorkspace).await;
        let router = fixture.router();
        let task = waiting_on(&fixture, HEAD).await;
        let body = if event == EVENT_WORKFLOW_RUN {
            failed_run(&fixture)
        } else {
            failed_check(&fixture, HEAD)
        };
        let status = deliver(&router, event, &body).await;
        assert!(status.is_success(), "{event}: {status}");
        assert_eq!(
            observe(&fixture, &task).await,
            Observed::of(DurableTaskState::Ready, 2, false, 1),
            "{event} on the waited head wakes the task at its next generation"
        );
        fixture.cleanup().await;
    }
}

// Value: protects=a result on another head leaves the wait and queues nothing;
// fails_when=any finished check in the repository wakes every waiting task;
// seam=the signed App ingress over live Postgres.
#[tokio::test]
#[ignore = "needs live Postgres and NATS: make test-integration-rustd"]
async fn a_check_on_another_head_wakes_nothing() {
    let fixture = Fixture::create().await;
    fixture.seed(Mapped::ToWorkspace).await;
    let router = fixture.router();
    let task = waiting_on(&fixture, &"a".repeat(40)).await;
    for (event, body) in [
        (EVENT_WORKFLOW_RUN, failed_run(&fixture)),
        (EVENT_CHECK_RUN, failed_check(&fixture, HEAD)),
    ] {
        let status = deliver(&router, event, &body).await;
        assert!(status.is_success(), "{event}: {status}");
    }
    assert_eq!(
        observe(&fixture, &task).await,
        Observed::of(DurableTaskState::Waiting, 1, true, 0),
        "a result on another head wakes nothing"
    );
    fixture.cleanup().await;
}

// Value: protects=a redelivered result wakes its task once, even after the
// task waits again on the same head, while a new result still wakes it;
// fails_when=a replay queues a second attempt; seam=the signed App ingress
// over live Postgres, keyed by the delivery's replay key.
#[tokio::test]
#[ignore = "needs live Postgres and NATS: make test-integration-rustd"]
async fn a_replayed_check_delivery_wakes_the_task_once() {
    let fixture = Fixture::create().await;
    fixture.seed(Mapped::ToWorkspace).await;
    let router = fixture.router();
    let task = waiting_on(&fixture, HEAD).await;
    let body = failed_run(&fixture);
    for _ in 0..2 {
        assert!(
            deliver(&router, EVENT_WORKFLOW_RUN, &body)
                .await
                .is_success()
        );
    }
    assert_eq!(
        observe(&fixture, &task).await,
        Observed::of(DurableTaskState::Ready, 2, false, 1),
        "the replay wakes nothing more"
    );
    wait_again(&fixture, &task).await;
    assert!(
        deliver(&router, EVENT_WORKFLOW_RUN, &body)
            .await
            .is_success()
    );
    assert_eq!(
        observe(&fixture, &task).await,
        Observed::of(DurableTaskState::Waiting, 2, true, 1),
        "a replay never wakes the task's later wait on the same head"
    );
    let rerun = body.replace("\"run_attempt\": 2", "\"run_attempt\": 3");
    assert_ne!(rerun, body, "the rerun is a different delivery");
    assert!(
        deliver(&router, EVENT_WORKFLOW_RUN, &rerun)
            .await
            .is_success()
    );
    assert_eq!(
        observe(&fixture, &task).await,
        Observed::of(DurableTaskState::Ready, 3, false, 1),
        "a new result on the head wakes the later wait"
    );
    fixture.cleanup().await;
}
