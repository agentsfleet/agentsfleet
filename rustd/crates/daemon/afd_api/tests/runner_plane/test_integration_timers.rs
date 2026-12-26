//! Fenced runner `/v1/runners/me/runs/{run_id}/timers` validation, stale-fence
//! refusal, list/cancel, and archived-fleet fire (`cancelled_race`) proofs.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::borrow::Cow;
use std::sync::Arc;

use af_core::{clock, id::Uuid7};
use af_crypto::entropy::Entropy;
use af_observability::test_util::Capture as MetricsCapture;
use af_wire::runner::{
    AssignedPolicy, CapabilityReport, HeartbeatRequest, NetworkPolicy, RegisterRequest, SandboxTier,
};
use af_wire::turn::TurnKind;
use afd_auth::scope::ScopeSet;
use afd_cron::{TimerDispatcher, TurnTimerHandler};
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, OwnedRows, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_fleet::run::{Billed, Runs};
use afd_runner::Runners;
use afd_turns::{IncomingTurn, Key, Producer, Reply, Turns};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::harness::{self, Fleet, code_of, json_body, send};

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

async fn seed_timer_verb_fleet(
    database: &afd_db::Db,
    cleanup: &mut OwnedRows,
    now: jiff::Timestamp,
) -> (Uuid7, Uuid7, Uuid7, String) {
    let tenant = mint_id();
    let workspace = mint_id();
    let fleet = mint_id();
    let tag = format!("timer-verb-{}", mint_id());
    cleanup.record("DELETE FROM identity.tenants WHERE id = $1", &tenant);
    cleanup.record_text("DELETE FROM runner.runners WHERE labels ? $1::text", &tag);

    let mut conn = database.acquire().await.expect("pooled connection");
    TenantSeed::new(&tenant)
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("seed tenant");
    WorkspaceSeed::new(&workspace, &tenant)
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("seed workspace");
    let tags = [tag.as_str()];
    FleetSeed::new(
        &fleet,
        &workspace,
        &tenant,
        afd_state::FleetStatus::Active.as_str(),
    )
    .name("runner-timer-verb-fleet")
    .tags(&tags)
    .at(now)
    .insert(&mut *conn)
    .await
    .expect("seed fleet");
    (tenant, workspace, fleet, tag)
}

async fn seed_timer_verb_run(
    database: &afd_db::Db,
    cleanup: &mut OwnedRows,
    now: jiff::Timestamp,
) -> TimerVerbSeed {
    let (tenant, workspace, fleet, tag) = seed_timer_verb_fleet(database, cleanup, now).await;

    let runners = Runners::new(database.clone(), Entropy::new());
    let registered = runners
        .register(
            &RegisterRequest {
                host_id: Cow::Owned(format!("{tag}-host")),
                assigned_policy: AssignedPolicy {
                    durable_tasks_enabled: false,
                    decision_model_id: None,
                    sandbox_tier: SandboxTier::Firecracker,
                    network_policy: NetworkPolicy::AllowAll,
                    registry_allowlist: Vec::new(),
                    worker_count: 1,
                },
                labels: vec![Cow::Borrowed(tag.as_str())],
            },
            "fixture:operator",
            now,
        )
        .await
        .expect("register runner");
    runners
        .heartbeat(
            &registered.runner_id,
            &HeartbeatRequest {
                capability_report: Some(CapabilityReport {
                    durable_tasks_v1: false,
                    build_id: None,
                    engine: af_wire::runner::SandboxEngine::Firecracker,
                    isolation: af_wire::runner::Isolation::HardwareVm,
                    kvm: af_wire::runner::Kvm::Usable,
                    sandboxes_max: None,
                }),
                ..afd_runner::NO_REPORT
            },
            None,
            now,
        )
        .await
        .expect("heartbeat runner");

    let bus = harness::bus().await;
    let turns = Turns::for_tests(database.clone(), bus.clone());
    let runs = Runs::new(database.clone(), bus, Entropy::new());
    let _admitted = turns
        .admit_runnable(IncomingTurn {
            producer: Producer::Steer,
            key: Key::Repeated("timer-verb-seed-turn"),
            fleet: &fleet,
            workspace: &workspace,
            actor: "steer:fixture",
            event_type: TurnKind::Chat,
            request_json: r#"{"message":"arm a timer"}"#,
            reply: Reply::None,
            sender_id: None,
        })
        .await
        .expect("admit seed turn");
    let acquired = runs
        .select(&registered.runner_id, &[])
        .await
        .expect("select waiting work")
        .expect("runnable turn");
    let issued = runs
        .issue(
            &registered.runner_id,
            &acquired,
            Billed {
                tenant_id: &tenant,
                posture: "platform",
                provider: "openai",
                model: "gpt-4o-mini",
            },
            now,
        )
        .await
        .expect("issue run")
        .expect("issued run");

    TimerVerbSeed {
        fleet,
        run_id: issued.run_id,
        fence: acquired.fence.as_u64(),
        token: registered.token.expose().to_owned(),
        turns,
    }
}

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
            .get("timers")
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
    let seed = seed_timer_verb_run(&database, &mut cleanup, now).await;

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
