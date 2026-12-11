//! `GET /v1/auth/cli-config` TOML discovery, zero-DB proof, and preflight audience isolation.

use afd_db::test_util::statements::{Window, counted_database};
use agentsfleetd::serve::boot;
use agentsfleetd::supervisor::Supervisor;
use agentsfleetd::test_util::install_subscriber;
use axum::http::StatusCode;
use serde_json::{Value, json};

use super::{AUDIENCE, CLIENT_ID, direct_client, toml_env};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_cli_config_serves_toml_identity_without_env() {
    install_subscriber();
    let (database, owner) = counted_database().await;
    let nats = afd_bus::test_util::lane_url().expect("lane NATS URL");
    let api_url = database.api_url();
    let dir = tempfile::tempdir().expect("tempdir");
    let toml_path = dir.path().join("agentsfleetd.toml");
    std::fs::write(
        &toml_path,
        format!(
            "[server]\napp_url = \"https://app.toml-fixture.test\"\n\n[identity]\nissuer = \"https://clerk.toml-fixture.test\"\naudience = \"{AUDIENCE}\"\nclient_id = \"{CLIENT_ID}\"\napi = \"https://api.clerk.toml-fixture.test/v1\"\n"
        ),
    )
    .expect("write toml");
    let toml_str = toml_path.to_string_lossy().into_owned();

    let mut supervisor = Supervisor::new();
    let booted = boot(&toml_env(&toml_str, &api_url, &nats), 0, &mut supervisor)
        .await
        .expect("daemon boots with [identity] read purely from agentsfleetd.toml");
    tokio::time::sleep(std::time::Duration::from_millis(250)).await;

    let client = direct_client();
    let window = Window::open(&owner).await;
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

    let no_client_toml = dir.path().join("no-client.toml");
    std::fs::write(
        &no_client_toml,
        format!(
            "[identity]\nissuer = \"https://clerk.toml-fixture.test\"\naudience = \"{AUDIENCE}\"\napi = \"https://api.clerk.toml-fixture.test/v1\"\n"
        ),
    )
    .expect("write no-client toml");
    let no_client_str = no_client_toml.to_string_lossy().into_owned();
    let mut supervisor2 = Supervisor::new();
    let booted2 = boot(
        &toml_env(&no_client_str, &api_url, &nats),
        0,
        &mut supervisor2,
    )
    .await
    .expect("daemon boots without client_id");
    let resp2 = client
        .get(format!("http://{}/v1/auth/cli-config", booted2.address))
        .send()
        .await
        .expect("GET /v1/auth/cli-config unconfigured");
    assert_eq!(resp2.status(), StatusCode::SERVICE_UNAVAILABLE);

    // Boot must refuse client_id == audience so CLI tokens cannot cross audiences.
    let same_aud_toml = dir.path().join("same-aud.toml");
    std::fs::write(
        &same_aud_toml,
        format!(
            "[identity]\nissuer = \"https://clerk.toml-fixture.test\"\naudience = \"{AUDIENCE}\"\nclient_id = \"{AUDIENCE}\"\napi = \"https://api.clerk.toml-fixture.test/v1\"\n"
        ),
    )
    .expect("write same-aud toml");
    let same_aud_str = same_aud_toml.to_string_lossy().into_owned();
    let mut supervisor3 = Supervisor::new();
    assert!(
        boot(
            &toml_env(&same_aud_str, &api_url, &nats),
            0,
            &mut supervisor3
        )
        .await
        .is_err(),
        "boot must reject client_id == audience"
    );

    assert!(supervisor2.shutdown().await.is_clean());
    drop(booted2);
    owner.close().await;
    database.cleanup().await;
}
