//! Edge-case validation, sender-conditioned timer creation/listing, and 404 cancel
//! coverage for `/v1/runners/me/runs/{run_id}/timers`.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::{clock, error_code, id::Uuid7};
use af_crypto::entropy::Entropy;
use afd_auth::scope::ScopeSet;
use afd_cron::{NewSchedule, Schedules, Source};
use afd_db::config::DbRole;
use afd_db::test_util::{OwnedRows, TestDatabase, mint_id};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::integration_subagents::{seed_run, seed_run_for_timers};
use crate::harness::{Fleet, code_of, json_body, send};

#[tokio::test]
async fn integration_runner_timer_validation_cron_sender_and_missing_cancel() {
    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let now = clock::now();
    let mut cleanup = OwnedRows::new(&lane);
    let (run_id, fence, token) = seed_run_for_timers(&database, &mut cleanup, now).await;

    let router = Fleet::live(database.clone(), "runner_timers_edges", ScopeSet::EMPTY)
        .at(now)
        .with_live_runs(database.clone())
        .router();
    let base = format!("/v1/runners/me/runs/{run_id}/timers");
    let sender = mint_id();

    let bad_bodies = [
        json!({ "fencing_token": fence, "item_id": mint_id().as_str(), "call_number": 1, "prompt": "   ", "duration_seconds": 10 }),
        json!({ "fencing_token": fence, "item_id": mint_id().as_str(), "call_number": 2, "prompt": "zero iter", "duration_seconds": 10, "max_iterations": 0 }),
        json!({ "fencing_token": fence, "item_id": mint_id().as_str(), "call_number": 3, "prompt": "neither", "exact_timing": false }),
        json!({ "fencing_token": fence, "item_id": mint_id().as_str(), "call_number": 4, "prompt": "forbidden sender", "duration_seconds": 10, "timer_condition": "any", "cancel_sender_id": sender.as_str() }),
        json!({ "fencing_token": fence, "item_id": mint_id().as_str(), "call_number": 5, "prompt": "cron sender", "cron_expression": "*/5 * * * *", "cancel_sender_id": sender.as_str() }),
        json!({ "fencing_token": fence, "item_id": mint_id().as_str(), "call_number": 6, "prompt": "feb 31", "cron_expression": "0 0 31 2 *" }),
    ];
    for body in bad_bodies {
        let resp = send(
            &router,
            Method::POST,
            &base,
            Some(&token),
            &body.to_string(),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{body}");
    }

    // Valid one-shot with `timer_condition: "sender"` + valid `cancel_sender_id`, plus valid cron (`never`).
    let ok_sender = json!({
        "fencing_token": fence,
        "item_id": mint_id().as_str(),
        "call_number": 10,
        "prompt": "wait for child",
        "duration_seconds": 30,
        "timer_condition": "sender",
        "cancel_sender_id": sender.as_str()
    });
    let resp = send(
        &router,
        Method::POST,
        &base,
        Some(&token),
        &ok_sender.to_string(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::CREATED);

    let ok_cron = json!({
        "fencing_token": fence,
        "item_id": mint_id().as_str(),
        "call_number": 11,
        "prompt": "hourly tick",
        "cron_expression": "0 * * * *"
    });
    let resp = send(
        &router,
        Method::POST,
        &base,
        Some(&token),
        &ok_cron.to_string(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::CREATED);

    // Listing covers both `CancelCondition::Sender` and `CancelCondition::Never` in `summary_of`.
    let listed = send(
        &router,
        Method::GET,
        &format!("{base}?fencing_token={fence}"),
        Some(&token),
        "",
    )
    .await;
    assert_eq!(listed.status(), StatusCode::OK);
    let body: Value = json_body(listed).await;
    assert_eq!(
        body.get("timers")
            .and_then(Value::as_array)
            .expect("timers")
            .len(),
        2
    );

    // Cancelling an absent timer returns 404 SCHEDULE_NOT_FOUND.
    let missing_cancel = format!("{base}/{}?fencing_token={fence}", mint_id().as_str());
    let resp = send(&router, Method::DELETE, &missing_cancel, Some(&token), "").await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    assert_eq!(code_of(resp).await, error_code::SCHEDULE_NOT_FOUND.as_str());

    cleanup.finish().await.expect("cleanup rows");
    database.close().await;
    lane.cleanup().await;
}

async fn post_timer_id(router: &axum::Router, base: &str, token: &str, body: &Value) -> Uuid7 {
    let resp = send(router, Method::POST, base, Some(token), &body.to_string()).await;
    assert_eq!(resp.status(), StatusCode::CREATED);
    let parsed = json_body(resp).await;
    let raw = parsed
        .get("timer_id")
        .and_then(Value::as_str)
        .expect("timer_id");
    Uuid7::parse(raw).expect("uuid")
}

async fn assert_unified_schedules(
    schedules: &Schedules,
    workspace: &Uuid7,
    fleet: &Uuid7,
    fleet_cron_id: &Uuid7,
    oneshot_id: &Uuid7,
    now: jiff::Timestamp,
) {
    let all = schedules
        .list_in_workspace(workspace, fleet)
        .await
        .expect("list unified schedules");
    assert_eq!(all.len(), 3);
    let fleet_cron = all
        .iter()
        .find(|s| &s.schedule_id == fleet_cron_id)
        .expect("fleet cron in tenant schedules");
    assert_eq!(fleet_cron.source, Source::Fleet);
    assert!(!fleet_cron.once);
    assert_eq!(fleet_cron.timezone, "Asia/Kolkata");
    let bare_oneshot = all
        .iter()
        .find(|s| &s.schedule_id == oneshot_id)
        .expect("bare one-shot in tenant schedules");
    assert_eq!(bare_oneshot.source, Source::Fleet);
    assert!(bare_oneshot.once);
    assert_eq!(bare_oneshot.cron, "@once");
    assert_eq!(bare_oneshot.view(now).description, "One-time (UTC)");
    assert!(
        schedules
            .one_in_workspace(workspace, fleet, oneshot_id)
            .await
            .expect("select bare one-shot")
            .is_some()
    );
}

async fn assert_cancel_boundaries(
    router: &axum::Router,
    schedules: &Schedules,
    base: &str,
    ctx: (&Uuid7, &Uuid7, &str, u64),
    ids: [&Uuid7; 3],
) {
    let (workspace, fleet, token, fence) = ctx;
    let [human_id, fleet_cron_id, oneshot_id] = ids;
    let cancel_human = format!("{base}/{}?fencing_token={fence}", human_id.as_str());
    let refused = send(router, Method::DELETE, &cancel_human, Some(token), "").await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        code_of(refused).await,
        error_code::SCHEDULE_NOT_FLEET_OWNED.as_str()
    );

    let cancel_cron = format!("{base}/{}?fencing_token={fence}", fleet_cron_id.as_str());
    let deleted = send(router, Method::DELETE, &cancel_cron, Some(token), "").await;
    assert_eq!(deleted.status(), StatusCode::NO_CONTENT);

    assert!(
        schedules
            .delete_in_workspace(workspace, fleet, oneshot_id)
            .await
            .expect("tenant cancels bare one-shot")
    );
    assert!(
        !schedules
            .delete_in_workspace(workspace, fleet, oneshot_id)
            .await
            .expect("repeat cancel is false")
    );
    let remaining = schedules
        .list_in_workspace(workspace, fleet)
        .await
        .expect("list remaining");
    assert_eq!(
        remaining.iter().map(|s| &s.schedule_id).collect::<Vec<_>>(),
        vec![human_id]
    );

    let stale_cron = send(
        router,
        Method::POST,
        base,
        Some(token),
        &json!({
            "fencing_token": fence + 1,
            "item_id": mint_id().as_str(),
            "call_number": 3,
            "prompt": "stale cron",
            "cron_expression": "0 * * * *"
        })
        .to_string(),
    )
    .await;
    assert_eq!(stale_cron.status(), StatusCode::CONFLICT);
    assert_eq!(
        code_of(stale_cron).await,
        error_code::RUN_STALE_FENCING_TOKEN.as_str()
    );

    // Exhaust the per-fleet schedule cap (16 fleet-authored schedules) so the 17th cron hits `finish_created`'s refusal arm.
    for idx in 0..afd_cron::ScheduleCaps::DEFAULT_MAX_FLEET_AUTHORED_PER_FLEET {
        let filled = schedules
            .create(
                workspace,
                NewSchedule {
                    fleet,
                    source: Source::Fleet,
                    cron: "0 * * * *",
                    timezone: "UTC",
                    message: &format!("cap slot {idx}"),
                    once: false,
                    exact_timing: false,
                    max_iterations: None,
                    daemon: false,
                },
                jiff::Timestamp::now(),
            )
            .await
            .expect("seed fleet schedule")
            .expect("fleet schedule fits under cap");
        let _ = filled.schedule_id;
    }
    let over_cap = send(
        router,
        Method::POST,
        base,
        Some(token),
        &json!({
            "fencing_token": fence,
            "item_id": mint_id().as_str(),
            "call_number": 4,
            "prompt": "over fleet cap",
            "cron_expression": "0 * * * *"
        })
        .to_string(),
    )
    .await;
    assert_eq!(
        code_of(over_cap).await,
        afd_cron::Refused::FleetCapReached.code().as_str()
    );
}

#[tokio::test]
async fn integration_runner_timers_surface_in_tenant_schedules_and_protect_human_schedules() {
    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let now = clock::now();
    let mut cleanup = OwnedRows::new(&lane);
    let seeded = seed_run(&database, &mut cleanup, now).await;

    let router = Fleet::live(database.clone(), "runner_timers_unified", ScopeSet::EMPTY)
        .at(now)
        .with_live_runs(database.clone())
        .router();
    let base = format!("/v1/runners/me/runs/{}/timers", seeded.run_id);

    let fleet_cron_id = post_timer_id(
        &router,
        &base,
        &seeded.token,
        &json!({
            "fencing_token": seeded.fence,
            "item_id": mint_id().as_str(),
            "call_number": 1,
            "prompt": "morning check",
            "cron_expression": "0 * * * *",
            "timezone": "Asia/Kolkata",
            "max_iterations": 5
        }),
    )
    .await;
    let oneshot_id = post_timer_id(
        &router,
        &base,
        &seeded.token,
        &json!({
            "fencing_token": seeded.fence,
            "item_id": mint_id().as_str(),
            "call_number": 2,
            "prompt": "ping once",
            "duration_seconds": 120
        }),
    )
    .await;

    let schedules = Schedules::new(database.clone(), Entropy::new());
    let human = schedules
        .create(
            &seeded.workspace,
            NewSchedule {
                fleet: &seeded.fleet,
                source: Source::Api,
                cron: "*/15 * * * *",
                timezone: "UTC",
                message: "human watch",
                once: false,
                exact_timing: false,
                max_iterations: None,
                daemon: false,
            },
            now,
        )
        .await
        .expect("create api schedule")
        .expect("api schedule accepted");

    assert_unified_schedules(
        &schedules,
        &seeded.workspace,
        &seeded.fleet,
        &fleet_cron_id,
        &oneshot_id,
        now,
    )
    .await;
    assert_cancel_boundaries(
        &router,
        &schedules,
        &base,
        (
            &seeded.workspace,
            &seeded.fleet,
            &seeded.token,
            seeded.fence,
        ),
        [&human.schedule_id, &fleet_cron_id, &oneshot_id],
    )
    .await;

    cleanup.finish().await.expect("cleanup rows");
    database.close().await;
    lane.cleanup().await;
}
