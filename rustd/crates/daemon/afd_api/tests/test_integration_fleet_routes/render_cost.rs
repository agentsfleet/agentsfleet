//! Fresh fleet creation skips the empty schedule read, replayed creation reads
//! schedules that landed since, and a fleet read holds one pool checkout.

use super::fixture::{FIRST_MESSAGE, Fixture, SESSION};
use super::{json_body, mint, send};
use af_observability::metrics::declared::database;
use af_observability::metrics::label::database::{AcquireOutcome, PoolRole};
use af_observability::semconv::{LABEL_OUTCOME, LABEL_ROLE};
use af_observability::test_util::Capture;
use afd_db::test_util::statements::{Window, counted_database};
use http::{Method, StatusCode};
use serde_json::{Value, json};

/// Counts successful `api` pool acquisitions recorded since process start.
fn api_acquires(metrics: &Capture) -> u64 {
    metrics.histogram_count(
        database::POOL_ACQUIRE_DURATION.wire_name(),
        &[
            (LABEL_ROLE, PoolRole::Api.as_str()),
            (LABEL_OUTCOME, AcquireOutcome::Acquired.as_str()),
        ],
    )
}

/// Posts a nightly schedule to `fleet_id` and returns its `schedule_id`.
async fn create_schedule(router: &axum::Router, f: &Fixture, fleet_id: &str) -> String {
    let response = send(
        router,
        Method::POST,
        &format!("{}/schedules", f.fleet(fleet_id)),
        Some(SESSION),
        &json!({ "cron": "0 3 * * *", "message": "nightly audit" }).to_string(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    json_body(response).await["schedule_id"]
        .as_str()
        .expect("created schedule id")
        .to_owned()
}

/// Sends `POST /fleets` and returns `(status, body, acquires, total_sql, schedule_sql)`.
async fn measured_create(
    metrics: &Capture,
    owner: &afd_db::Db,
    router: &axum::Router,
    f: &Fixture,
    payload: &str,
) -> (StatusCode, Value, u64, u64, u64) {
    let acquires_before = api_acquires(metrics);
    let window = Window::open(owner).await;
    let response = send(router, Method::POST, &f.fleets(), Some(SESSION), payload).await;
    let ran = window.close().await;
    let acquires = api_acquires(metrics) - acquires_before;
    let status = response.status();
    let body = json_body(response).await;
    (
        status,
        body,
        acquires,
        ran.total(),
        ran.calls_containing("fleet.schedules"),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fresh_create_skips_schedules_and_replayed_create_reads_them() {
    let metrics = Capture::install();
    let (lane, owner) = counted_database().await;
    let f = Fixture::in_database(lane).await;
    let router = f.signed_in(f.owner.as_str());
    let payload = json!({
        "message": FIRST_MESSAGE,
        "operation_id": mint(),
        "model_ref": f.model,
    })
    .to_string();

    let (status, fresh, fresh_acquires, fresh_sql, fresh_sched_sql) =
        measured_create(&metrics, &owner, &router, &f, &payload).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(fresh["replayed"], false);
    assert_eq!(fresh["fleet"]["schedules"]["items"], json!([]));
    assert_eq!(
        fresh_sched_sql, 0,
        "fresh create must skip fleet.schedules (acquires={fresh_acquires}, total_sql={fresh_sql})"
    );
    assert_eq!(
        fresh_acquires, 2,
        "fresh create should take 2 pool checkouts (prepare + create tx), not 3 (total_sql={fresh_sql})"
    );

    let fleet_id = fresh["fleet"]["id"].as_str().expect("fleet id").to_owned();
    let schedule_id = create_schedule(&router, &f, &fleet_id).await;

    let (status, replayed, replay_acquires, replay_sql, replay_sched_sql) =
        measured_create(&metrics, &owner, &router, &f, &payload).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replayed["replayed"], true);
    let items = replayed["fleet"]["schedules"]["items"]
        .as_array()
        .expect("replayed schedules");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["schedule_id"], json!(schedule_id));
    assert_eq!(
        replay_sched_sql, 1,
        "replayed create must query fleet.schedules (acquires={replay_acquires}, total_sql={replay_sql})"
    );
    assert_eq!(
        replay_acquires, 4,
        "replayed create should drop Creations::read from 3 checkouts to 1 (total_sql={replay_sql})"
    );

    owner.close().await;
    f.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fleet_read_uses_one_pool_checkout_for_creations_read() {
    let metrics = Capture::install();
    let (lane, owner) = counted_database().await;
    let f = Fixture::in_database(lane).await;
    let router = f.signed_in(f.owner.as_str());
    let created = f.create_fleet(&router, SESSION).await;
    let fleet_id = created["fleet"]["id"]
        .as_str()
        .expect("fleet id")
        .to_owned();
    let _schedule = create_schedule(&router, &f, &fleet_id).await;

    let acquires_before = api_acquires(&metrics);
    let window = Window::open(&owner).await;
    let response = send(&router, Method::GET, &f.fleet(&fleet_id), Some(SESSION), "").await;
    let ran = window.close().await;
    let acquires = api_acquires(&metrics) - acquires_before;

    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["id"], json!(fleet_id));
    assert_eq!(
        body["schedules"]["items"]
            .as_array()
            .expect("schedules")
            .len(),
        1
    );
    assert_eq!(
        acquires,
        2,
        "GET /fleets/{{id}} should take 1 checkout for Creations::read + 1 for schedules() (total_sql={})",
        ran.total()
    );

    owner.close().await;
    f.cleanup().await;
}
