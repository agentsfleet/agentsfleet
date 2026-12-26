//! The failing check that wakes the task: the installation its delivery
//! names, the secret it is verified with, and the signed delivery itself.
#![cfg_attr(
    not(target_os = "linux"),
    expect(
        dead_code,
        reason = "KVM entry points run on Linux; helpers stay typechecked on every host"
    )
)]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;
use af_webhook::Scheme;
use serde_json::json;

use super::failing_pr::{REPOSITORY, REPOSITORY_ID};
use super::wait::DEADLINE;
use crate::e2e::Scenario;

/// What the platform App's vault bag verifies a delivery with.
const WEBHOOK_SECRET: &str = "pr-fixer-webhook-secret";

/// The installation the scenario's workspace connected.
pub(super) async fn installation(scene: &Scenario) -> u64 {
    let mut conn = scene.booted.database.acquire().await.expect("connection");
    let installation: String = sqlx::query_scalar(
        "SELECT i.external_account_id \
          FROM connector.installs i \
          JOIN identity.workspaces w ON w.tenant_id = i.tenant_id \
          WHERE w.id = $1 AND i.provider = $2",
    )
    .bind(&scene.workspace)
    .bind(afd_connector::Provider::GitHub.id())
    .fetch_one(&mut *conn)
    .await
    .expect("the workspace's GitHub installation");
    installation.parse().expect("a numeric installation id")
}

/// Seals the platform App's webhook secret into the platform workspace
/// `admin`, where a GitHub delivery is verified.
pub(super) async fn seal_webhook_secret(scene: &Scenario, admin: &Uuid7) {
    crate::definition_install::seal_kind(
        &scene.booted,
        admin,
        "app-github",
        afd_vault::Kind::PlatformKey,
        &json!({"webhook_secret": WEBHOOK_SECRET}).to_string(),
        scene.seeded_at,
    )
    .await;
}

/// Delivers GitHub's signed `check_run` for a check on `head` that finished
/// failing.
pub(super) async fn fail_check(scene: &Scenario, installation: u64, head: &str) {
    let body = json!({
        "action": "completed",
        "check_run": {"head_sha": head, "status": "completed", "conclusion": "failure"},
        "repository": {"id": REPOSITORY_ID, "full_name": REPOSITORY},
        "installation": {"id": installation},
    })
    .to_string();
    let signature = af_webhook::test_util::signature(
        Scheme::BodyHex,
        WEBHOOK_SECRET.as_bytes(),
        None,
        body.as_bytes(),
    )
    .expect("the delivery signs");
    let response = afd_identity::direct(DEADLINE)
        .build()
        .expect("a bounded delivery client")
        .post(format!("{}/v1/ingress/github", scene.base))
        .header(Scheme::BodyHex.signature_header(), signature)
        .header("x-github-event", "check_run")
        .header("x-github-delivery", head)
        .header("content-type", "application/json")
        .body(body)
        .send()
        .await
        .expect("the delivery answers");
    assert_eq!(response.status(), reqwest::StatusCode::OK);
}
