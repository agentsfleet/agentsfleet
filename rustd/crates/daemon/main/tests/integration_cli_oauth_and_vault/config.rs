//! `GET /v1/auth/cli-config` TOML discovery, zero-DB proof, and preflight audience isolation.

use std::time::Duration;

use af_core::error_code;
use afd_db::test_util::statements::{Window, counted_database};
use agentsfleetd::error::BootFailure;
use agentsfleetd::serve::boot;
use agentsfleetd::supervisor::Supervisor;
use agentsfleetd::test_util::install_subscriber;
use axum::http::StatusCode;
use serde_json::{Value, json};

use super::{AUDIENCE, CLIENT_ID, direct_client, toml_env};

/// Terminal idle-probe SQL fragments from all four DB-backed background workers
/// (outbound delivery, timer dispatcher, checkpoint maintenance, memory ingest).
const BOOT_IDLE_PROBE_MARKERS: [&str; 4] = [
    "min(claim_expires_at)",
    "MIN(fire_at)",
    "runner.checkpoint_purges",
    "GREATEST(next_attempt_at",
];

async fn wait_for_boot_idle_probes(boot_window: &Window) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let snap = boot_window.snapshot().await;
        if BOOT_IDLE_PROBE_MARKERS
            .iter()
            .all(|marker| snap.calls_containing(marker) > 0)
        {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "background workers did not finish initial idle probes within 15s: {:?}",
            snap.statements()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn write_identity_toml(dir: &tempfile::TempDir, name: &str, body: &str) -> String {
    let path = dir.path().join(name);
    std::fs::write(&path, body).expect("write toml");
    path.to_string_lossy().into_owned()
}

async fn assert_cli_config_served_zero_db(
    dir: &tempfile::TempDir,
    owner: &afd_db::Db,
    api_url: &str,
    nats: &str,
    client: &reqwest::Client,
) {
    let toml_str = write_identity_toml(
        dir,
        "agentsfleetd.toml",
        &format!(
            "[server]\napp_url = \"https://app.toml-fixture.test\"\n\n[identity]\nissuer = \"https://clerk.toml-fixture.test\"\naudience = \"{AUDIENCE}\"\nclient_id = \"{CLIENT_ID}\"\napi = \"https://api.clerk.toml-fixture.test/v1\"\n"
        ),
    );
    let boot_window = Window::open(owner).await;
    let mut supervisor = Supervisor::new();
    let booted = boot(&toml_env(&toml_str, api_url, nats), 0, &mut supervisor)
        .await
        .expect("daemon boots with [identity] read purely from agentsfleetd.toml");
    wait_for_boot_idle_probes(&boot_window).await;
    drop(boot_window.close().await);
    let window = Window::open(owner).await;
    let resp = client
        .get(format!("http://{}/v1/auth/cli-config", booted.address))
        .send()
        .await
        .expect("GET /v1/auth/cli-config");
    let ran = window.close().await;
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = resp.json().await.expect("json body");
    assert_eq!(
        body,
        json!({
            "issuer": "https://clerk.toml-fixture.test",
            "client_id": CLIENT_ID,
            "app_url": "https://app.toml-fixture.test"
        })
    );
    assert_eq!(ran.total(), 0, "ran: {:?}", ran.statements());
    assert!(supervisor.shutdown().await.is_clean());
    drop(booted);
}

async fn assert_missing_client_id_returns_503(
    dir: &tempfile::TempDir,
    api_url: &str,
    nats: &str,
    client: &reqwest::Client,
) {
    let no_client = write_identity_toml(
        dir,
        "no-client.toml",
        &format!(
            "[identity]\nissuer = \"https://clerk.toml-fixture.test\"\naudience = \"{AUDIENCE}\"\napi = \"https://api.clerk.toml-fixture.test/v1\"\n"
        ),
    );
    let mut supervisor = Supervisor::new();
    let booted = boot(&toml_env(&no_client, api_url, nats), 0, &mut supervisor)
        .await
        .expect("daemon boots without client_id");
    let resp = client
        .get(format!("http://{}/v1/auth/cli-config", booted.address))
        .send()
        .await
        .expect("GET /v1/auth/cli-config unconfigured");
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body: Value = resp.json().await.expect("503 json body");
    assert_eq!(
        body.get("error_code").and_then(Value::as_str),
        Some(error_code::AUTH_UNAVAILABLE.as_str())
    );
    assert!(supervisor.shutdown().await.is_clean());
    drop(booted);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_cli_config_serves_toml_identity_without_env() {
    install_subscriber();
    let (database, owner) = counted_database().await;
    let nats = afd_bus::test_util::lane_url().expect("lane NATS URL");
    let api_url = database.api_url();
    let dir = tempfile::tempdir().expect("tempdir");
    let client = direct_client();
    assert_cli_config_served_zero_db(&dir, &owner, &api_url, &nats, &client).await;
    assert_missing_client_id_returns_503(&dir, &api_url, &nats, &client).await;

    let same_aud = write_identity_toml(
        &dir,
        "same-aud.toml",
        &format!(
            "[identity]\nissuer = \"https://clerk.toml-fixture.test\"\naudience = \"{AUDIENCE}\"\nclient_id = \"{AUDIENCE}\"\napi = \"https://api.clerk.toml-fixture.test/v1\"\n"
        ),
    );
    let mut supervisor = Supervisor::new();
    let err = boot(&toml_env(&same_aud, &api_url, &nats), 0, &mut supervisor)
        .await
        .expect_err("boot must reject client_id == audience");
    assert!(
        matches!(err, BootFailure::Environment(_)),
        "expected BootFailure::Environment, got {err:?}"
    );
    let rendered = err.to_string();
    assert!(
        rendered.contains("OIDC_CLIENT_ID"),
        "boot failure must name OIDC_CLIENT_ID, got: {rendered}"
    );

    owner.close().await;
    database.cleanup().await;
}
