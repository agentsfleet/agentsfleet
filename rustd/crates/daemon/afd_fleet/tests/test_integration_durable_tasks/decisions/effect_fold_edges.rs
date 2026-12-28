//! Edge-case proofs for folded effect confirmation on purged tasks and
//! issue-time target/status races.

use af_core::error_code;
use afd_fleet::{durable_task::DurableTaskLifecycle as _, test_util::github::Server};

use super::{
    super::fixture::{Case, exercise, id},
    effect_fold_cost::{next_task_changed, subscribe_tail, valid},
    fixture::Decisions,
    github_authority,
    publication_refusal::prepared,
    publication_transport::{preparation, script},
};

async fn confirm_purged_task(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let task_id = id(&task.durable_task_id);
    let server = Server::start(vec![]).await;
    let tasks = github_authority::publisher(&fixture, &server).await;
    let input = prepared(case, task).await;
    script(&server);

    let (db, fleet_id) = (
        case.held.fixtures.database.clone(),
        case.scope.fleet_id.clone(),
    );
    server.observe_requests(move |method, path| {
        let (db, fleet_id) = (db.clone(), fleet_id.clone());
        async move {
            if method == "POST" && path == "/graphql" {
                let mut conn = db.acquire().await.expect("db");
                for stmt in [
                    "DELETE FROM loops.runs WHERE fleet_id = $1",
                    "DELETE FROM fleet.fleets WHERE id = $1",
                ] {
                    sqlx::query(stmt)
                        .bind(&fleet_id)
                        .execute(&mut *conn)
                        .await
                        .expect("purge");
                }
            }
        }
    });

    let mut tail = subscribe_tail(case).await;
    let err = tasks
        .publish_effect(case.run(), &valid(input))
        .await
        .expect_err("readback after purge fails");
    assert_eq!(err.code(), error_code::RUN_NOT_FOUND);
    let row: (String, Option<String>, bool) = sqlx::query_as(
        "SELECT status, commit_oid, target IS NULL FROM fleet.task_commits WHERE durable_task_id = $1",
    )
    .bind(&task_id)
    .fetch_one(&mut *case.held.fixtures.database.acquire().await.expect("db"))
    .await
    .expect("retained commit row");
    assert_eq!(row, ("confirmed".to_owned(), Some("3".repeat(40)), true));
    assert_eq!(next_task_changed(&mut tail).await, None);
    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
}

async fn issue_mutation_race(case: &Case, sql: &'static str, expected_code: error_code::ErrorCode) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let task_id = id(&task.durable_task_id);
    let server = Server::start(vec![]).await;
    let tasks = github_authority::publisher(&fixture, &server).await;
    let input = prepared(case, task).await;
    preparation(&server);

    let (db, tid) = (case.held.fixtures.database.clone(), task_id.clone());
    server.observe_requests(move |method, path| {
        let (db, tid) = (db.clone(), tid.clone());
        async move {
            if method == "POST" && path.ends_with("/git/trees") {
                sqlx::query(sql)
                    .bind(&tid)
                    .execute(&mut *db.acquire().await.expect("db"))
                    .await
                    .expect("mutate");
            }
        }
    });

    let err = tasks
        .publish_effect(case.run(), &valid(input))
        .await
        .expect_err("issue refuses race");
    assert_eq!(err.code(), expected_code);
    let used: i32 = sqlx::query_scalar("SELECT used_commits FROM fleet.tasks WHERE id = $1")
        .bind(&task_id)
        .fetch_one(&mut *case.held.fixtures.database.acquire().await.expect("db"))
        .await
        .expect("used_commits");
    assert_eq!(used, 0, "failed issue must not debit used_commits");
    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
}

#[tokio::test]
async fn test_integration_confirm_purged_task_and_issue_fold_edges() {
    exercise(confirm_purged_task).await;
    exercise(async |case: &Case| {
        let fixture = Decisions::create(case).await;
        let api_input = prepared(case, fixture.bind_api_only_goal().await).await;
        assert_eq!(
            fixture
                .tasks
                .publish_effect(case.run(), &valid(api_input))
                .await
                .expect_err("api-only")
                .code(),
            error_code::DURABLE_TASK_INVALID_TARGET
        );
        fixture.model.finish().await.expect("fixture cleanup");
    })
    .await;
    exercise(async |case: &Case| {
        issue_mutation_race(
            case,
            "UPDATE fleet.tasks SET target = jsonb_set(target, '{head}', to_jsonb(repeat('e', 40))) WHERE id = $1",
            error_code::DURABLE_TASK_STALE_STATE,
        )
        .await;
    })
    .await;
    exercise(async |case: &Case| {
        issue_mutation_race(
            case,
            "UPDATE fleet.task_commits SET status = 'refused', updated_at = now() WHERE durable_task_id = $1",
            error_code::DURABLE_TASK_EFFECT_UNCERTAIN,
        )
        .await;
    })
    .await;
}
