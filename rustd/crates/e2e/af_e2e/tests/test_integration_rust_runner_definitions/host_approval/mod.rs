//! Strict three-posture egress enforcement for web reads and redirects.
//!
//! Per-host allowlists do not bypass `http_egress = 'restricted'`; a restricted
//! fleet fails closed without contacting DNS, TCP, or web vendors even when a
//! historical host grant row exists, whereas a public (`Public internet`) fleet
//! follows redirects directly without raising per-host approval cards.

mod boundaries;
mod script;

use afr_engine_firecracker::test_util::KvmHost;
use agentsfleetd::supervisor::Supervisor;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::definition_run::{runner, settled};
use crate::e2e::Scenario;
use crate::e2e_seed_keys::seed_tenant_key;
use crate::test_integration_tenant_registry::mint_tenant_token;
use crate::test_integration_tool_trace::tenant_get;
use boundaries::{Pages, Vendors};
use script::{Posture, SENTINEL, model};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restricted_fleet_blocks_public_web_fetch_even_with_host_grant() {
    exercise(Posture::Restricted).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn public_fleet_follows_redirect_without_host_approval_card() {
    exercise(Posture::Public).await;
}

async fn exercise(posture: Posture) {
    let mut supervisor = Supervisor::new();
    let vendors = Vendors::start().await;
    let scene = vendors
        .scenario(&mut supervisor, posture == Posture::Public)
        .await;
    let pages = Pages::serve().await;
    let (network, dns) = pages.network();
    let (model, transcript) = model(posture);
    let home = tempfile::tempdir().expect("runner home");
    let KvmHost {
        engine,
        probe,
        guard,
    } = crate::kvm_host::boot();
    let stop = CancellationToken::new();
    let running = tokio::spawn(runner(
        &scene,
        home.path(),
        (Box::new(engine), probe),
        network,
        (model, None),
        stop.clone(),
    ));
    let status = settled(&scene, &scene.turn_id).await;
    let asked = transcript.asked();
    assert_eq!(status.as_deref(), Some("processed"), "{asked:?}");
    script::assert_outcome(&asked, posture);
    match posture {
        Posture::Restricted => pages.assert_untouched(&dns),
        Posture::Public => pages.assert_followed(&dns),
    }
    vendors.assert_idle(&scene).await;
    assert_no_approval_cards(&scene).await;
    assert_thread(&scene, posture).await;
    stop.cancel();
    running.await.expect("runner joins").expect("runner stops");
    guard.close().expect("the toolbox unmounts");
    supervisor.shutdown().await;
    scene.cleanup().await;
}

async fn assert_no_approval_cards(scene: &Scenario) {
    let mut connection = scene
        .booted
        .database
        .acquire()
        .await
        .expect("gate connection");
    let pending: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM fleet.approvals WHERE fleet_id = $1 AND turn_id = $2",
    )
    .bind(&scene.fleet)
    .bind(&scene.turn_id)
    .fetch_one(&mut *connection)
    .await
    .expect("approval gate count");
    assert_eq!(pending, 0, "three-posture egress raises no host cards");
}

async fn assert_thread(scene: &Scenario, posture: Posture) {
    let token = mint_tenant_token();
    seed_tenant_key(&scene.booted, &scene.tenant, &token, scene.seeded_at).await;
    let client = afd_identity::direct(std::time::Duration::from_secs(10))
        .build()
        .expect("tenant client");
    let path = format!(
        "/v1/workspaces/{}/fleets/{}/turns/{}",
        scene.workspace, scene.fleet, scene.turn_id
    );
    let turn = tenant_get(&client, scene, &token, &path).await;
    assert_eq!(turn["response_text"], posture.answer());
    assert!(!turn.to_string().contains("fixture-private"));
    match posture {
        Posture::Restricted => {
            assert!(
                has_call(&turn, "web_fetch", "failed"),
                "restricted web_fetch failed: {turn}"
            );
            assert!(!has_call(&turn, "web_fetch", "succeeded"), "{turn}");
            assert!(!turn.to_string().contains(SENTINEL), "{turn}");
        }
        Posture::Public => {
            assert!(
                has_call(&turn, "http_request", "succeeded"),
                "public redirect read succeeded: {turn}"
            );
            assert!(turn.to_string().contains(SENTINEL), "{turn}");
        }
    }
}

fn has_call(turn: &Value, name: &str, status: &str) -> bool {
    turn["tool_calls"]["calls"].as_array().is_some_and(|calls| {
        calls
            .iter()
            .any(|call| call["name"] == name && call["status"] == status)
    })
}
