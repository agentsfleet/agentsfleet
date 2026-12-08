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
    sqlx::query_scalar("SELECT count(*) FROM thread.timers WHERE fleet_id = $1")
        .bind(fleet)
        .fetch_one(&mut *database.acquire().await.expect("pooled connection"))
        .await
        .expect("count timers")
}

#[tokio::test]
async fn integration_timer_verb_rejects_invalid_input_stale_fence_and_archived_fleet() {
    let metrics = MetricsCapture::install();
    let before_cancelled_race = metrics.sum(
        "agentsfleet_timers_fired_total",
        &[("timer_type", "one_shot"), ("outcome", "cancelled_race")],
    );

    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let tenant = mint_id();
    let workspace = mint_id();
    let fleet = mint_id();
    let tag = format!("timer-verb-{}", mint_id());
    let mut cleanup = OwnedRows::new(&lane);
    cleanup.record("DELETE FROM identity.tenants WHERE id = $1", &tenant);
    cleanup.record_text("DELETE FROM runner.runners WHERE labels ? $1::text", &tag);

    let now = clock::now();
    {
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
    }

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
    let runs = Runs::new(database.clone(), bus.clone(), Entropy::new());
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

    let fence = acquired.fence.as_u64();
    let router = Fleet::live(database.clone(), "runner_timers", ScopeSet::EMPTY)
        .at(now)
        .with_live_runs(database.clone())
        .router();
    let token = registered.token.expose();
    let base_path = format!("/v1/runners/me/runs/{}/timers", issued.run_id);

    // 1. Zero duration -> 400 RFC 7807 error with zero rows written.
    let zero_duration = json!({
        "fencing_token": fence,
        "item_id": mint_id().as_str(),
        "call_number": 1,
        "prompt": "invalid zero duration",
        "duration_seconds": 0
    })
    .to_string();
    let resp = send(
        &router,
        Method::POST,
        &base_path,
        Some(token),
        &zero_duration,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let code = code_of(resp).await;
    assert!(
        code.starts_with("UZ-"),
        "expected UZ-* error code, got {code}"
    );
    assert_eq!(count_timers(&database, &fleet).await, 0);

    // 2. timer_condition = sender without cancel_sender_id -> 400 with zero rows written.
    let missing_sender = json!({
        "fencing_token": fence,
        "item_id": mint_id().as_str(),
        "call_number": 2,
        "prompt": "missing sender uuid",
        "duration_seconds": 30,
        "timer_condition": "sender"
    })
    .to_string();
    let resp = send(
        &router,
        Method::POST,
        &base_path,
        Some(token),
        &missing_sender,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let code = code_of(resp).await;
    assert!(
        code.starts_with("UZ-"),
        "expected UZ-* error code, got {code}"
    );
    assert_eq!(count_timers(&database, &fleet).await, 0);

    // 3. Stale fencing_token -> 409 UZ-RUN-004 with zero rows written.
    let stale_fence = json!({
        "fencing_token": fence + 99,
        "item_id": mint_id().as_str(),
        "call_number": 3,
        "prompt": "stale fence refusal",
        "duration_seconds": 30
    })
    .to_string();
    let resp = send(&router, Method::POST, &base_path, Some(token), &stale_fence).await;
    assert_eq!(resp.status(), StatusCode::CONFLICT);
    assert_eq!(
        code_of(resp).await,
        af_core::error_code::RUN_STALE_FENCING_TOKEN.as_str()
    );
    assert_eq!(count_timers(&database, &fleet).await, 0);

    // 4. Valid one-shot timer -> 201 Created { timer_id, fire_at }, visible in GET, cancelable via DELETE.
    let item_1 = mint_id();
    let valid_body = json!({
        "fencing_token": fence,
        "item_id": item_1.as_str(),
        "call_number": 4,
        "prompt": "check deploy status",
        "duration_seconds": 5,
        "timer_condition": "any"
    })
    .to_string();
    let resp = send(&router, Method::POST, &base_path, Some(token), &valid_body).await;
    assert_eq!(resp.status(), StatusCode::CREATED);
    let created_json: Value = json_body(resp).await;
    let timer_id = created_json["timer_id"]
        .as_str()
        .expect("timer_id string")
        .to_owned();
    assert_eq!(timer_id, item_1.as_str());
    assert!(created_json["fire_at"].as_str().is_some());

    let list_path = format!("{base_path}?fencing_token={fence}");
    let list_resp = send(&router, Method::GET, &list_path, Some(token), "").await;
    assert_eq!(list_resp.status(), StatusCode::OK);
    let listed: Value = json_body(list_resp).await;
    assert_eq!(listed["timers"].as_array().expect("timers array").len(), 1);

    // Create a second timer and cancel it via DELETE.
    let item_2 = mint_id();
    let second_body = json!({
        "fencing_token": fence,
        "item_id": item_2.as_str(),
        "call_number": 5,
        "prompt": "cancel me",
        "duration_seconds": 60
    })
    .to_string();
    let resp = send(&router, Method::POST, &base_path, Some(token), &second_body).await;
    assert_eq!(resp.status(), StatusCode::CREATED);
    let cancel_path = format!("{base_path}/{}?fencing_token={fence}", item_2.as_str());
    let cancel_resp = send(&router, Method::DELETE, &cancel_path, Some(token), "").await;
    assert_eq!(cancel_resp.status(), StatusCode::NO_CONTENT);

    // 5. Archive the fleet, make the remaining timer due, and dispatch -> cancelled_at + outcome="cancelled_race".
    {
        let mut conn = database.acquire().await.expect("pooled connection");
        sqlx::query("UPDATE fleet.fleets SET status = $2 WHERE id = $1")
            .bind(&fleet)
            .bind(afd_state::FleetStatus::Archived.as_str())
            .execute(&mut *conn)
            .await
            .expect("archive fleet");
        sqlx::query(
            "UPDATE thread.timers SET fire_at = statement_timestamp() - interval '2 seconds' WHERE id = $1",
        )
        .bind(&item_1)
        .execute(&mut *conn)
        .await
        .expect("backdate timer fire_at");
    }

    let handler = Arc::new(TurnTimerHandler::new(turns));
    let dispatcher = TimerDispatcher::new(database.clone(), handler);
    let claimed = dispatcher
        .claim_and_dispatch_once()
        .await
        .expect("dispatch archived-fleet timer");
    assert_eq!(claimed, 1);

    let was_cancelled: bool =
        sqlx::query_scalar("SELECT cancelled_at IS NOT NULL FROM thread.timers WHERE id = $1")
            .bind(&item_1)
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
    assert_eq!(
        after_cancelled_race - before_cancelled_race,
        1,
        "archived-fleet fire must record outcome=\"cancelled_race\""
    );

    cleanup.finish().await.expect("cleanup rows");
    database.close().await;
    lane.cleanup().await;
}
