//! A static handle (`Claim::Unowned`) stored under `"github"` must be refused
//! with `InvalidTarget` on every durable-task GitHub session entry point.

use af_core::clock;
use afd_fleet::durable_task::{
    DurableTaskLifecycle as _, DurableTaskRefusal, DurableTaskReportOwner as _, DurableTasks,
    Github, HeadRefresh,
};
use afd_fleet::test_util::github::Server;
use afd_vault::{Kind, SecretBody};
use serde_json::{json, value::RawValue};

use super::{
    super::fixture::{Case, exercise, id},
    effect_readback::seed,
    fixture::Decisions,
    github_cost::{insert_github_connection, mark_ready},
    publication_refusal::prepared,
};

async fn overwrite_github_handle(fixture: &Decisions<'_>, payload: &serde_json::Value) {
    let raw = RawValue::from_string(payload.to_string()).expect("valid json handle");
    fixture
        .vault
        .tenant_upsert(
            &fixture.case.held.acquired.opened.tenant_id,
            "github",
            &SecretBody::parse(&raw, Kind::Connection).expect("connection body"),
            clock::now(),
        )
        .await
        .expect("overwrite github handle");
}

async fn seed_static_pat_target(
    case: &Case,
    fixture: &Decisions<'_>,
    server: &Server,
) -> DurableTasks {
    let mut bytes = [0u8; 4];
    af_crypto::entropy::Entropy::new()
        .fill(&mut bytes)
        .expect("entropy");
    let install = u32::from_be_bytes(bytes).max(1);
    let pool = &case.held.fixtures.database;
    insert_github_connection(
        pool,
        &case.held.acquired.opened.tenant_id,
        &install.to_string(),
    )
    .await;
    sqlx::query(
        "UPDATE fleet.tasks SET target=jsonb_set(target,'{installation_id}',to_jsonb($2::bigint)) WHERE fleet_id=$1",
    )
    .bind(&case.held.fleet)
    .bind(i64::from(install))
    .execute(&mut *pool.acquire().await.expect("db"))
    .await
    .expect("bind task target installation");
    let mut deps = fixture.dependencies.clone();
    deps.github = Some(Github::new(
        case.held.fixtures.plane(),
        server.client.clone(),
    ));
    DurableTasks::new(case.held.runs.clone(), case.turns.clone(), deps)
}

async fn assert_static_pat_rejected(
    case: &Case,
    fixture: &Decisions<'_>,
    tasks: &DurableTasks,
    task: &af_wire::durable_task::DecisionDurableTaskVersion,
    handles: &[serde_json::Value],
) {
    let task_id = id(&task.durable_task_id);
    for handle in handles {
        overwrite_github_handle(fixture, handle).await;
        let input = garde::Unvalidated::new(prepared(case, task.clone()).await)
            .validate()
            .expect("bounded input");
        let err = tasks
            .publish_effect(case.run(), &input)
            .await
            .expect_err("static PAT refused on publisher session");
        assert_eq!(err.code(), DurableTaskRefusal::InvalidTarget.code());
    }
    let effect = seed(case, &task_id, 99, "unknown").await;
    for handle in handles {
        overwrite_github_handle(fixture, handle).await;
        let err = tasks
            .effect(case.run(), &effect)
            .await
            .expect_err("static PAT refused on read session");
        assert_eq!(err.code(), DurableTaskRefusal::InvalidTarget.code());
    }
    mark_ready(case, &task_id).await;
    for handle in handles {
        overwrite_github_handle(fixture, handle).await;
        assert_eq!(
            tasks
                .refresh_head(case.scope.clone(), task_id.clone())
                .await
                .expect("static PAT InvalidTarget maps to Proceed without HTTP"),
            HeadRefresh::Proceed
        );
    }
}

#[tokio::test]
async fn test_static_pat_under_github_is_refused_as_invalid_target() {
    exercise(async |case: &Case| {
        let fixture = Decisions::create(case).await;
        let task = fixture.bind_goal().await;
        // Zero scripted replies and no App endpoint: any outbound GitHub HTTP call fails loudly.
        let server = Server::start(vec![]).await;
        let tasks = seed_static_pat_target(case, &fixture, &server).await;
        let handles = [
            json!({"app": "static", "token": "ghp_static_pat"}),
            json!({"app": "static", "token": "ghp_static_pat", "installation_id": 77}),
        ];
        assert_static_pat_rejected(case, &fixture, &tasks, &task, &handles).await;
        server.finish().await;
        fixture.model.finish().await.expect("fixture cleanup");
    })
    .await;
}
