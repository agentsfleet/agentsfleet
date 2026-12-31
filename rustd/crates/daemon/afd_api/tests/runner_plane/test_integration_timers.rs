//! Fenced runner `/v1/runners/me/runs/{run_id}/timers` validation, stale-fence
//! refusal, list/cancel, and archived-fleet fire (`cancelled_race`) proofs.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::sync::Arc;

use af_core::{clock, id::Uuid7};
use af_observability::test_util::Capture as MetricsCapture;
use af_wire::turn::TurnKind;
use afd_auth::scope::ScopeSet;
use afd_cron::{TimerDispatcher, TurnTimerHandler};
use afd_db::config::DbRole;
use afd_db::test_util::{OwnedRows, TestDatabase, mint_id};
use afd_turns::{Producer, Turns};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::harness::{Fleet, code_of, json_body, send};

async fn count_timers(database: &afd_db::Db, fleet: &Uuid7) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM loops.timers WHERE fleet_id = $1")
        .bind(fleet)
        .fetch_one(&mut *database.acquire().await.expect("pooled connection"))
        .await
        .expect("count timers")
}

struct TimerVerbSeed {
    fleet: Uuid7,
    run_id: Uuid7,
    fence: u64,
    token: String,
    turns: Turns,
}

mod seed;
use seed::seed_timer_verb_run;

async fn verify_timer_refusals(
    router: &axum::Router,
    database: &afd_db::Db,
    seed: &TimerVerbSeed,
    base_path: &str,
) {
    let cases = [
        (
            StatusCode::BAD_REQUEST,
            None,
            json!({
                "fencing_token": seed.fence,
                "item_id": mint_id().as_str(),
                "call_number": 1,
                "prompt": "invalid zero duration",
                "duration_seconds": 0
            }),
        ),
        (
            StatusCode::BAD_REQUEST,
            None,
            json!({
                "fencing_token": seed.fence,
                "item_id": mint_id().as_str(),
                "call_number": 2,
                "prompt": "missing sender uuid",
                "duration_seconds": 30,
                "timer_condition": "sender"
            }),
        ),
        (
            StatusCode::CONFLICT,
            Some(af_core::error_code::RUN_STALE_FENCING_TOKEN.as_str()),
            json!({
                "fencing_token": seed.fence + 99,
                "item_id": mint_id().as_str(),
                "call_number": 3,
                "prompt": "stale fence refusal",
                "duration_seconds": 30
            }),
        ),
    ];
    for (expected_status, exact_code, body) in cases {
        let resp = send(
            router,
            Method::POST,
            base_path,
            Some(&seed.token),
            &body.to_string(),
        )
        .await;
        assert_eq!(resp.status(), expected_status);
        let code = code_of(resp).await;
        if let Some(exact) = exact_code {
            assert_eq!(code, exact);
        } else {
            assert!(
                code.starts_with("UZ-"),
                "expected UZ-* error code, got {code}"
            );
        }
        assert_eq!(count_timers(database, &seed.fleet).await, 0);
    }
}

async fn verify_archived_fleet_timer_dispatch(
    database: &afd_db::Db,
    seed: &TimerVerbSeed,
    item_1: &Uuid7,
    metrics: &MetricsCapture,
    before_cancelled_race: u64,
) {
    let mut conn = database.acquire().await.expect("pooled connection");
    sqlx::query("UPDATE fleet.fleets SET status = $2 WHERE id = $1")
        .bind(&seed.fleet)
        .bind(afd_state::FleetStatus::Archived.as_str())
        .execute(&mut *conn)
        .await
        .expect("archive fleet");
    sqlx::query(
        "UPDATE loops.timers SET fire_at = statement_timestamp() - interval '2 seconds' WHERE id = $1",
    )
    .bind(item_1)
    .execute(&mut *conn)
    .await
    .expect("backdate timer fire_at");
    drop(conn);

    let handler = Arc::new(TurnTimerHandler::new(seed.turns.clone()));
    let dispatcher = TimerDispatcher::new(database.clone(), handler);
    let claimed = dispatcher
        .claim_and_dispatch_once()
        .await
        .expect("dispatch archived-fleet timer");
    assert!(
        claimed >= 1,
        "expected archived-fleet timer to be claimed, got {claimed}"
    );

    let was_cancelled: bool =
        sqlx::query_scalar("SELECT cancelled_at IS NOT NULL FROM loops.timers WHERE id = $1")
            .bind(item_1)
            .fetch_one(&mut *database.acquire().await.expect("pooled connection"))
            .await
            .expect("read timer cancelled_at");
    assert!(
        was_cancelled,
        "archived-fleet timer fire must stamp cancelled_at"
    );
    let after_cancelled_race = metrics.sum(
        "agentsfleet_timers_fired_total",
        &[("timer_type", "one_shot"), ("outcome", "cancelled_race")],
    );
    assert!(
        after_cancelled_race > before_cancelled_race,
        "archived-fleet fire must record outcome=\"cancelled_race\" (before={before_cancelled_race}, after={after_cancelled_race})"
    );
}

async fn verify_timer_create_list_cancel(
    router: &axum::Router,
    seed: &TimerVerbSeed,
    base_path: &str,
) -> Uuid7 {
    let item_1 = mint_id();
    let valid_body = json!({
        "fencing_token": seed.fence,
        "item_id": item_1.as_str(),
        "call_number": 4,
        "prompt": "check deploy status",
        "duration_seconds": 5,
        "timer_condition": "any"
    })
    .to_string();
    let resp = send(
        router,
        Method::POST,
        base_path,
        Some(&seed.token),
        &valid_body,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::CREATED);
    let created_json: Value = json_body(resp).await;
    assert_eq!(
        created_json.get("timer_id").and_then(Value::as_str),
        Some(item_1.as_str())
    );
    assert!(
        created_json
            .get("fire_at")
            .and_then(Value::as_str)
            .is_some()
    );

    let list_path = format!("{base_path}?fencing_token={}", seed.fence);
    let list_resp = send(router, Method::GET, &list_path, Some(&seed.token), "").await;
    assert_eq!(list_resp.status(), StatusCode::OK);
    let listed: Value = json_body(list_resp).await;
    assert_eq!(
        listed
            .get("items")
            .and_then(Value::as_array)
            .expect("timers array")
            .len(),
        1
    );

    let item_2 = mint_id();
    let second_body = json!({
        "fencing_token": seed.fence,
        "item_id": item_2.as_str(),
        "call_number": 5,
        "prompt": "cancel me",
        "duration_seconds": 60
    })
    .to_string();
    let resp = send(
        router,
        Method::POST,
        base_path,
        Some(&seed.token),
        &second_body,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::CREATED);
    let cancel_path = format!(
        "{base_path}/{}?fencing_token={}",
        item_2.as_str(),
        seed.fence
    );
    let cancel_resp = send(router, Method::DELETE, &cancel_path, Some(&seed.token), "").await;
    assert_eq!(cancel_resp.status(), StatusCode::NO_CONTENT);
    item_1
}

#[tokio::test]
async fn test_integration_timer_verb_rejects_invalid_input_stale_fence_and_archived_fleet() {
    let metrics = MetricsCapture::install();
    let before_cancelled_race = metrics.sum(
        "agentsfleet_timers_fired_total",
        &[("timer_type", "one_shot"), ("outcome", "cancelled_race")],
    );
    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let now = clock::now();
    let mut cleanup = OwnedRows::new(&lane);
    let seed = seed_timer_verb_run(
        &database,
        &mut cleanup,
        now,
        (Producer::Steer, "steer:fixture", TurnKind::Chat),
    )
    .await;

    let router = Fleet::live(database.clone(), "runner_timers", ScopeSet::EMPTY)
        .at(now)
        .with_live_runs(database.clone())
        .router();
    let base_path = format!("/v1/runners/me/runs/{}/timers", seed.run_id);

    verify_timer_refusals(&router, &database, &seed, &base_path).await;
    let item_1 = verify_timer_create_list_cancel(&router, &seed, &base_path).await;
    verify_archived_fleet_timer_dispatch(
        &database,
        &seed,
        &item_1,
        &metrics,
        before_cancelled_race,
    )
    .await;

    cleanup.finish().await.expect("cleanup rows");
    database.close().await;
    lane.cleanup().await;
}

// Value: protects=scheduled work can schedule an independent follow-up;
// fails_when=a timer or schedule callback loses either create verb;
// seam=live runner routes read the issued turn actor and persist both timers.
#[tokio::test]
async fn callbacks_can_create_a_timer_and_a_schedule() {
    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let now = clock::now();
    let mut cleanup = OwnedRows::new(&lane);
    let router = Fleet::live(database.clone(), "runner_followups", ScopeSet::EMPTY)
        .at(now)
        .with_live_runs(database.clone())
        .router();
    for (producer, prefix) in [
        (Producer::TimerFire, "timer"),
        (Producer::ScheduleFire, "cron"),
    ] {
        let actor = format!("{prefix}:{}", mint_id());
        let seed = seed_timer_verb_run(
            &database,
            &mut cleanup,
            now,
            (producer, &actor, TurnKind::Cron),
        )
        .await;
        let path = format!("/v1/runners/me/runs/{}", seed.run_id);
        let timer = json!({
            "fencing_token": seed.fence, "item_id": mint_id().as_str(), "call_number": 1,
            "prompt": "check deployment", "duration_seconds": 60
        });
        let schedule = json!({
            "fencing_token": seed.fence, "item_id": mint_id().as_str(), "call_number": 2,
            "cron": "*/15 * * * *", "message": "publish progress"
        });
        for (verb, body) in [("timers", timer), ("schedules", schedule)] {
            let url = format!("{path}/{verb}");
            let resp = send(
                &router,
                Method::POST,
                &url,
                Some(&seed.token),
                &body.to_string(),
            )
            .await;
            assert_eq!(resp.status(), StatusCode::CREATED, "{prefix} to {verb}");
        }
        assert_eq!(count_timers(&database, &seed.fleet).await, 2);
    }
    cleanup.finish().await.expect("cleanup rows");
    database.close().await;
    lane.cleanup().await;
}
