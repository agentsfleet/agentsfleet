//! A running fleet asks a person to restore one restricted workspace secret,
//! connected app, or MCP server through the run it runs under: `POST L/access`.
//!
//! Booted as the schedules suites are (`crate::schedules::Assigned`): the
//! daemon's own router and run plane over the lane's Postgres and NATS, the
//! seeded event's run taken. Requesting a restricted resource raises one
//! restore card and answers 201; a repeat while the card is open, and a
//! request for an unrestricted workspace resource, answer 200 and raise none.
//!
//! Named `integration_*` like the rest of the live-service suite; run by
//! `make test-integration`.
#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test target: an unmet precondition should fail the test loudly, and a step \
              indexes the JSON it was answered"
)]

use af_crypto::entropy::Entropy;
use afd_api_wire::access::namespace;
use afd_api_wire::approval::GATE_TYPE_ACCESS_RESTORE;
use afd_connector::Provider;
use afd_db::test_util::{AccessRestrictionSeed, InstallSeed};
use agentsfleetd::supervisor::Supervisor;
use reqwest::Method;
use serde_json::{Value, json};

use crate::definition_install::{seal, seal_kind};
use crate::schedules::Assigned;

/// The workspace secret the cases ask for.
const SENTRY: &str = "sentry";

/// An identifier no run carries.
const UNKNOWN: &str = "0195b4ba-8d3a-7fff-8abc-ffffffffffff";

/// The held run's access verb.
fn access(held: &Assigned) -> String {
    format!("/v1/runners/me/runs/{}/access", held.run_id)
}

/// A request for `name` under the held run's fence.
fn asking(held: &Assigned, name: &str) -> Value {
    json!({"fencing_token": held.fence, "name": name})
}

/// Seals `body` under `name` in the held fleet's workspace.
async fn store(held: &Assigned, name: &str, body: &Value) {
    let scene = &held.scene;
    let body = body.to_string();
    seal(
        &scene.booted,
        &scene.workspace,
        name,
        &body,
        af_core::clock::now(),
    )
    .await;
}

/// Seals the [`SENTRY`] secret, sent only to its own host.
async fn store_sentry(held: &Assigned) {
    store(
        held,
        SENTRY,
        &json!({"host": "sentry.io", "token": "fixture"}),
    )
    .await;
}

/// Connects GitHub to the held fleet's workspace: the App installation's
/// handle in the vault and its routing row, as the connect flow writes both.
async fn connect_github(held: &Assigned) {
    let mut bytes = [0_u8; 4];
    Entropy::new()
        .fill(&mut bytes)
        .expect("the host provides entropy");
    let installation = u32::from_be_bytes(bytes).to_string();
    let handle = json!({"integration": Provider::GitHub.id(), "installation_id": installation});
    seal_kind(
        &held.scene.booted,
        &held.scene.workspace,
        Provider::GitHub.id(),
        afd_vault::Kind::Connection,
        &handle.to_string(),
        af_core::clock::now(),
    )
    .await;
    let mut conn = held.connection().await;
    let tenant: af_core::id::Uuid7 =
        sqlx::query_scalar("SELECT tenant_id FROM identity.workspaces WHERE id = $1")
            .bind(&held.scene.workspace)
            .fetch_one(&mut *conn)
            .await
            .expect("workspace tenant");
    let seed = InstallSeed::new(Provider::GitHub.id(), &installation, &tenant);
    seed.insert(&mut *conn)
        .await
        .expect("the installation maps to the organization");
}

/// The held fleet's access restrictions and its restore cards.
async fn rows(held: &Assigned) -> (i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM fleet.access_restrictions WHERE fleet_id = $1), \
         (SELECT count(*) FROM fleet.approvals WHERE fleet_id = $1 AND approval_type = $2)",
    )
    .bind(&held.scene.fleet)
    .bind(GATE_TYPE_ACCESS_RESTORE)
    .fetch_one(&mut *held.connection().await)
    .await
    .expect("restriction and card counts")
}

/// Answers `(status, error_code)` for one request as the held run.
async fn refused(held: &Assigned, path: &str, body: &Value) -> (u16, Value) {
    let (status, problem) = held.call(Method::POST, path, Some(body)).await;
    (status, problem["error_code"].clone())
}

/// A request for a restricted workspace secret raises one restore card; a
/// repeat while that card is open answers pending and raises no second.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_a_request_raises_one_card_and_a_repeat_finds_it_open() {
    let mut supervisor = Supervisor::new();
    let held = Box::pin(Assigned::boot(&mut supervisor)).await;
    store_sentry(&held).await;
    let restriction_id = AccessRestrictionSeed::new(&held.scene.fleet, namespace::VAULT, SENTRY)
        .insert(&mut *held.connection().await)
        .await
        .expect("seed restriction so human restore is required");
    let request = asking(&held, SENTRY);

    let (status, raised) = held
        .call(Method::POST, &access(&held), Some(&request))
        .await;
    assert_eq!(status, 201, "{raised}");
    assert!(raised["gate_id"].is_string(), "{raised}");
    let (status, open) = held
        .call(Method::POST, &access(&held), Some(&request))
        .await;

    assert_eq!(status, 200, "{open}");
    assert_eq!(raised["state"], "raised");
    assert_eq!(raised["restriction_id"], json!(restriction_id.as_str()));
    assert_eq!(open["state"], "pending");
    assert_eq!(open["restriction_id"], raised["restriction_id"]);
    assert_eq!(open["gate_id"], raised["gate_id"]);
    assert_eq!(rows(&held).await, (1, 1));
    held.finish(supervisor).await;
}

/// A request for an unrestricted workspace resource (secret or connected app
/// like `github`) is covered at once, with no card.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_an_unrestricted_workspace_resource_is_covered_with_no_card() {
    let mut supervisor = Supervisor::new();
    let held = Box::pin(Assigned::boot(&mut supervisor)).await;
    store_sentry(&held).await;
    connect_github(&held).await;

    for name in [SENTRY, Provider::GitHub.id()] {
        let (status, covered) = held
            .call(Method::POST, &access(&held), Some(&asking(&held, name)))
            .await;

        assert_eq!(status, 200, "{name}: {covered}");
        assert_eq!(covered["state"], "covered");
        assert_eq!(covered["restriction_id"], Value::Null);
        assert_eq!(
            covered["gate_id"],
            Value::Null,
            "a covered request raises no card"
        );
    }
    assert_eq!(rows(&held).await, (0, 0));
    held.finish(supervisor).await;
}

/// A name the workspace lacks, an unconnected integration, a stale fence, and
/// an unknown run are each refused with nothing written.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_access_refuses_missing_unconnected_and_unheld_requests() {
    let mut supervisor = Supervisor::new();
    let held = Box::pin(Assigned::boot(&mut supervisor)).await;
    let path = access(&held);

    let missing = refused(&held, &path, &asking(&held, SENTRY)).await;
    let unconnected = refused(&held, &path, &asking(&held, Provider::GitHub.id())).await;

    assert_eq!(missing, (404, json!("UZ-AGT-022")));
    assert_eq!(unconnected, (409, json!("UZ-AGT-023")));

    store_sentry(&held).await;
    let elsewhere = format!("/v1/runners/me/runs/{UNKNOWN}/access");
    let mut late = asking(&held, SENTRY);
    late["fencing_token"] = json!(held.fence + 1);
    assert_eq!(
        refused(&held, &path, &late).await,
        (409, json!("UZ-RUN-005"))
    );
    assert_eq!(
        refused(&held, &elsewhere, &asking(&held, SENTRY)).await,
        (404, json!("UZ-RUN-006"))
    );
    assert_eq!(rows(&held).await, (0, 0));
    held.finish(supervisor).await;
}
