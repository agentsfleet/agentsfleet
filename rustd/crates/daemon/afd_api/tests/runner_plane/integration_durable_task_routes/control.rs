//! Runner-plane `task_control` transitions, oversized frame rejection, and
//! scripted multi-task routing over live Postgres and NATS.

use af_core::id::Uuid7;
use af_wire::durable_task::{DurableTaskBindingItem, DurableTaskBindingsInput};
use af_wire::protocol::MESSAGE_BYTES_MAX;
use afd_db::test_util::mint_id;

use super::binding::start_task;
use super::*;

/// The control route for `durable_task_id` on `fixture`'s run.
fn control_path(fixture: &Fixture, durable_task_id: &str) -> String {
    path(fixture, &format!("{durable_task_id}/control"))
}

/// Stored status for `durable_task_id`.
async fn status_of(fixture: &Fixture, durable_task_id: &str) -> String {
    let id = Uuid7::parse(durable_task_id).expect("task id");
    sqlx::query_scalar("SELECT status FROM fleet.durable_tasks WHERE id = $1")
        .bind(&id)
        .fetch_one(&mut *fixture.database.acquire().await.expect("a connection"))
        .await
        .expect("task status")
}

/// Seeds a second fleet in the fixture workspace and one ready task on it so
/// cross-fleet control isolation is proven against a real sibling fleet.
async fn seed_foreign_task(fixture: &Fixture) -> Uuid7 {
    let fleet = mint_id();
    let task = mint_id();
    let item = mint_id();
    let turn = mint_id();
    let mut conn = fixture.database.acquire().await.expect("a connection");
    let mut tx = sqlx::Acquire::begin(&mut *conn)
        .await
        .expect("foreign task tx");
    let name = format!("sibling-{}", fleet.as_str());
    afd_db::test_util::FleetSeed::new(
        &fleet,
        &fixture.owner.workspace,
        &fixture.owner.tenant,
        afd_state::sql::FLEET_STATUS_ACTIVE,
    )
    .name(&name)
    .insert(&mut *tx)
    .await
    .expect("sibling fleet");
    sqlx::query(include_str!(
        "../../integration_fleet_durable_tasks/fixtures/seed_item.sql"
    ))
    .bind(&item)
    .bind(&fleet)
    .bind(&fixture.owner.workspace)
    .bind(&turn)
    .bind(0_i32)
    .bind(&task)
    .execute(&mut *tx)
    .await
    .expect("sibling item");
    sqlx::query(include_str!(
        "../../integration_fleet_durable_tasks/fixtures/seed_durable_task.sql"
    ))
    .bind(&task)
    .bind(&fleet)
    .bind(&item)
    .bind("Foreign fleet task")
    .bind(json!([]))
    .bind("ready")
    .bind(false)
    .bind(0_i64)
    .execute(&mut *tx)
    .await
    .expect("sibling task");
    tx.commit().await.expect("sibling commit");
    task
}

// Dimension 6.4 — `task_control` transitions pause, resume, cancel; refuses
// foreign fleet (`UZ-DT-001`), terminal `done` (`UZ-DT-002`), and unknown
// action (`UZ-REQ-001`) with nothing changed.
#[tokio::test]
async fn integration_the_fleet_pauses_resumes_and_cancels_a_task() {
    let fixture = Fixture::create().await;
    let bound = start_task(&fixture, "lint-fixer").await;
    let route = control_path(&fixture, &bound.task);

    let pause = json!({"fencing_token": fixture.run.fence, "action": "pause"});
    foreign_and_stale(&fixture, Method::POST, &route, &pause).await;
    assert_eq!(status_of(&fixture, &bound.task).await, "ready");

    let paused = call(&fixture, Method::POST, &route, &pause, StatusCode::OK).await;
    assert_eq!(field(&paused, "/state"), &json!("paused"));
    assert_eq!(status_of(&fixture, &bound.task).await, "paused");

    let resume = json!({"fencing_token": fixture.run.fence, "action": "resume"});
    let resumed = call(&fixture, Method::POST, &route, &resume, StatusCode::OK).await;
    assert_eq!(field(&resumed, "/state"), &json!("ready"));
    assert_eq!(status_of(&fixture, &bound.task).await, "ready");

    let cancel = json!({"fencing_token": fixture.run.fence, "action": "cancel"});
    let cancelled = call(&fixture, Method::POST, &route, &cancel, StatusCode::OK).await;
    assert_eq!(field(&cancelled, "/state"), &json!("cancelled"));
    assert_eq!(status_of(&fixture, &bound.task).await, "cancelled");

    // Another fleet's task -> UZ-DT-001, nothing changes.
    let foreign = seed_foreign_task(&fixture).await;
    let foreign_route = control_path(&fixture, foreign.as_str());
    let refused = call(
        &fixture,
        Method::POST,
        &foreign_route,
        &pause,
        StatusCode::NOT_FOUND,
    )
    .await;
    problem(&refused, "UZ-DT-001");
    assert_eq!(status_of(&fixture, foreign.as_str()).await, "ready");

    // A `done` task -> UZ-DT-002.
    let done = start_task(&fixture, "finished-task").await;
    sqlx::query(
        "UPDATE fleet.durable_tasks SET status = 'done', terminal_at = clock_timestamp() \
         WHERE id = $1",
    )
    .bind(Uuid7::parse(&done.task).expect("done task id"))
    .execute(&mut *fixture.database.acquire().await.expect("a connection"))
    .await
    .expect("mark task done");
    let done_refused = call(
        &fixture,
        Method::POST,
        &control_path(&fixture, &done.task),
        &pause,
        StatusCode::CONFLICT,
    )
    .await;
    problem(&done_refused, "UZ-DT-002");
    assert_eq!(status_of(&fixture, &done.task).await, "done");

    // Unknown action -> 400 UZ-REQ-001, live task unchanged.
    let live = start_task(&fixture, "active-task").await;
    let unknown = json!({"fencing_token": fixture.run.fence, "action": "explode"});
    let bad = call(
        &fixture,
        Method::POST,
        &control_path(&fixture, &live.task),
        &unknown,
        StatusCode::BAD_REQUEST,
    )
    .await;
    problem(&bad, "UZ-REQ-001");
    assert_eq!(status_of(&fixture, &live.task).await, "ready");

    fixture.finish().await;
}

// Dimension 6.6 — `text` one byte over the run frame is refused whole and
// writes no item or input row.
#[tokio::test]
async fn integration_a_task_input_over_the_frame_is_refused() {
    let fixture = Fixture::create().await;
    let bound = start_task(&fixture, "lint-fixer").await;
    let before: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM fleet.durable_task_items WHERE fleet_id = $1), \
                (SELECT count(*) FROM fleet.durable_task_inputs WHERE fleet_id = $1)",
    )
    .bind(&fixture.owner.fleet)
    .fetch_one(&mut *fixture.database.acquire().await.expect("a connection"))
    .await
    .expect("counts before");

    let oversized = serde_json::to_string(&DurableTaskBindingsInput {
        fencing_token: fixture.run.fence,
        source_turn_id: fixture.run.source.to_string(),
        operation_id: mint_id().to_string(),
        items: vec![DurableTaskBindingItem::Steer {
            durable_task_id: bound.task.clone(),
            text: "a".repeat(MESSAGE_BYTES_MAX + 1),
        }],
    })
    .expect("oversized binding json");
    let response = send(
        &fixture.router,
        Method::POST,
        &path(&fixture, "bindings"),
        Some(&fixture.runner.token),
        &oversized,
    )
    .await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);

    let after: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM fleet.durable_task_items WHERE fleet_id = $1), \
                (SELECT count(*) FROM fleet.durable_task_inputs WHERE fleet_id = $1)",
    )
    .bind(&fixture.owner.fleet)
    .fetch_one(&mut *fixture.database.acquire().await.expect("a connection"))
    .await
    .expect("counts after");
    assert_eq!(after, before, "oversized text writes no item or input");
    fixture.finish().await;
}

// Dimension 6.8 — scripted chat run routes `task_input` to "lint-fixer" and
// `task_control pause` to "test-fixer"; each lands only on its own task.
#[tokio::test]
async fn integration_scripted_routing_lands_each_call_on_its_task() {
    let fixture = Fixture::create().await;
    let lint = start_task(&fixture, "lint-fixer").await;
    let tests = start_task(&fixture, "test-fixer").await;

    let steer = serde_json::to_value(DurableTaskBindingsInput {
        fencing_token: fixture.run.fence,
        source_turn_id: fixture.run.source.to_string(),
        operation_id: mint_id().to_string(),
        items: vec![DurableTaskBindingItem::Steer {
            durable_task_id: lint.task.clone(),
            text: "use pnpm, not npm".to_owned(),
        }],
    })
    .expect("steer json");
    call(
        &fixture,
        Method::POST,
        &path(&fixture, "bindings"),
        &steer,
        StatusCode::CREATED,
    )
    .await;

    let pause = json!({"fencing_token": fixture.run.fence, "action": "pause"});
    let paused = call(
        &fixture,
        Method::POST,
        &control_path(&fixture, &tests.task),
        &pause,
        StatusCode::OK,
    )
    .await;
    assert_eq!(field(&paused, "/state"), &json!("paused"));

    assert_eq!(status_of(&fixture, &lint.task).await, "ready");
    assert_eq!(status_of(&fixture, &tests.task).await, "paused");

    let inputs: Vec<(Uuid7, String)> = sqlx::query_as(
        "SELECT durable_task_id, accepted_text FROM fleet.durable_task_inputs \
         WHERE fleet_id = $1 ORDER BY created_at, id",
    )
    .bind(&fixture.owner.fleet)
    .fetch_all(&mut *fixture.database.acquire().await.expect("a connection"))
    .await
    .expect("task inputs");
    assert_eq!(
        inputs,
        vec![(
            Uuid7::parse(&lint.task).expect("lint id"),
            "use pnpm, not npm".to_owned(),
        )],
        "only lint-fixer received the task_input"
    );
    fixture.finish().await;
}
