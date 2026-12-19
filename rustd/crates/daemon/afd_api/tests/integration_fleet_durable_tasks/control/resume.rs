//! Resume stays in the native turn queue and refuses foreign children.

use afd_auth::scope::{Scope, ScopeSet};
use afd_db::test_util::TestDatabase;
use http::{Method, StatusCode, header};
use serde_json::{Value, json};

use super::super::fixture::DurableTasks;
use super::{concurrent_control, patch, preserved, queued, read_durable_task, resource_tag};
use crate::harness::{Fleet, json_body, send_with_headers};

#[tokio::test]
async fn durable_task_resume_queues_one_continuation_and_refuses_foreign_children() {
    let lane = TestDatabase::shared();
    let fixture = DurableTasks::create(&lane).await;
    let router = Fleet::live(
        fixture.base.database.clone(),
        &fixture.base.subject,
        ScopeSet::from_scopes(&[Scope::FleetRead, Scope::FleetWrite]),
    )
    .with_live_api_key(&fixture.base.token, &fixture.base.subject)
    .with_owned_workspace(fixture.base.workspace.clone())
    .router();
    let paused = pause(&router, &fixture).await;
    let ready_tag = resume(&router, &fixture, paused).await;
    assert_eq!(
        queued(&fixture).await,
        1,
        "retries and same-state requests cannot queue another run"
    );
    foreign_control(&router, &fixture, &ready_tag).await;
    fixture.base.cleanup().await;
}

async fn pause(router: &axum::Router, fixture: &DurableTasks<'_>) -> (Value, String) {
    let (_, first_tag) = read_durable_task(router, fixture, 2).await;
    let response = patch(
        router,
        fixture,
        2,
        json!({"state":"paused","expected_generation":1}),
        &first_tag,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let paused_tag = resource_tag(&response);
    (json_body(response).await, paused_tag)
}

async fn resume(
    router: &axum::Router,
    fixture: &DurableTasks<'_>,
    (paused, paused_tag): (Value, String),
) -> String {
    let body = json!({"state":"ready","expected_generation":2});
    let (ready, ready_tag) = concurrent_control(
        router,
        fixture,
        &fixture.item(2),
        &body.to_string(),
        &paused_tag,
    )
    .await;
    preserved(&paused, &ready);
    assert_eq!(ready.pointer("/context/state"), Some(&json!("ready")));
    assert_eq!(ready.pointer("/context/generation"), Some(&json!(3)));
    let response = patch(router, fixture, 2, body, &paused_tag).await;
    assert_eq!(response.status(), StatusCode::PRECONDITION_FAILED);
    let response = patch(
        router,
        fixture,
        2,
        json!({"state":"ready","expected_generation":3}),
        &ready_tag,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json_body(response).await, ready);
    ready_tag
}

async fn foreign_control(router: &axum::Router, fixture: &DurableTasks<'_>, tag: &str) {
    let path = format!(
        "/v1/workspaces/{}/fleets/{}/durable_tasks/{}",
        fixture.base.workspace,
        afd_db::test_util::mint_id(),
        fixture.ids[2]
    );
    let body = json!({"state":"cancelled","expected_generation":3}).to_string();
    let response = send_with_headers(
        router,
        Method::PATCH,
        &path,
        Some(&fixture.base.token),
        &body,
        &[(header::IF_MATCH, tag)],
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let foreign = fixture.base.other_workspace().await;
    let router = Fleet::live(
        fixture.base.database.clone(),
        &fixture.base.subject,
        ScopeSet::from_scopes(&[Scope::FleetWrite]),
    )
    .with_live_api_key(&fixture.base.token, &fixture.base.subject)
    .with_owned_workspace(foreign.clone())
    .router();
    let path = format!(
        "/v1/workspaces/{foreign}/fleets/{}/durable_tasks/{}",
        fixture.base.fleet, fixture.ids[2]
    );
    let response = send_with_headers(
        &router,
        Method::PATCH,
        &path,
        Some(&fixture.base.token),
        &body,
        &[(header::IF_MATCH, tag)],
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn durable_task_resume_admits_a_task_that_used_many_runs() {
    let lane = TestDatabase::shared();
    let fixture = DurableTasks::create(&lane).await;
    let router = Fleet::live(
        fixture.base.database.clone(),
        &fixture.base.subject,
        ScopeSet::from_scopes(&[Scope::FleetRead, Scope::FleetWrite]),
    )
    .with_live_api_key(&fixture.base.token, &fixture.base.subject)
    .with_owned_workspace(fixture.base.workspace.clone())
    .router();
    pause(&router, &fixture).await;
    let mut connection = fixture
        .base
        .database
        .acquire()
        .await
        .expect("usage connection");
    sqlx::query("UPDATE fleet.tasks SET used_runs=10000 WHERE id=$1")
        .bind(&fixture.ids[2])
        .execute(&mut *connection)
        .await
        .expect("ten thousand runs used");
    drop(connection);
    let (before, before_tag) = read_durable_task(&router, &fixture, 2).await;
    let response = patch(
        &router,
        &fixture,
        2,
        json!({"state":"ready","expected_generation":2}),
        &before_tag,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let (after, after_tag) = read_durable_task(&router, &fixture, 2).await;
    assert_eq!(after.pointer("/context/state"), Some(&json!("ready")));
    assert_eq!(
        after.pointer("/context/usage"),
        before.pointer("/context/usage"),
        "resuming keeps every measured counter"
    );

    // Signed-in person edits durable-task statements (`control.rs:82,105-112`, `statements.rs:108-112`).
    let _capture = af_core::test_util::trace::Capture::install();
    let scopes = ScopeSet::from_scopes(&[Scope::FleetRead, Scope::FleetWrite]);
    let signed_in = Fleet::live(
        fixture.base.database.clone(),
        &fixture.base.subject,
        scopes.clone(),
    )
    .with_dashboard_holding(&fixture.base.subject, scopes)
    .with_owned_workspace(fixture.base.workspace.clone())
    .router();
    let edited = send_with_headers(
        &signed_in,
        Method::PATCH,
        &fixture.item(2),
        Some("eyJ.signedin.fixture"),
        &json!({
            "expected_generation": after.pointer("/context/generation").expect("generation"),
            "questions": [{
                "id": "done",
                "question": "Is the updated goal satisfied?",
                "criteria": { "true": "yes", "false": "no" }
            }]
        })
        .to_string(),
        &[(header::IF_MATCH, after_tag.as_str())],
    )
    .await;
    assert_eq!(edited.status(), StatusCode::OK);
    fixture.base.cleanup().await;
}
