//! Revoked secret exclusion from the next run over the booted `agentsfleetd`
//! HTTP plane and live Postgres.

use std::sync::Arc;

use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use afd_credential::secrets::Registry;
use afd_db::test_util::GrantSeed;
use afd_fleet::policy::approved::Approved;
use afd_vault::Vault;
use axum::http::StatusCode;
use serde_json::json;

use super::GOOD_KEK;
use super::sign_in::Harness;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_revoked_secret_absent_from_next_run() {
    let h = Harness::start().await;

    let created = h
        .post_secret(&json!({
            "name": "grafana",
            "kind": "custom_secret",
            "data": { "token": "glsa-revoke-fixture", "host": "randy.grafana.net" }
        }))
        .await;
    assert_eq!(created.status(), StatusCode::CREATED);

    let kek = Arc::new(Kek::from_hex(GOOD_KEK).expect("kek"));
    let vault = Vault::new(h.booted.database.clone(), kek, Entropy::new());
    let empty_mcp = std::collections::BTreeSet::new();
    let declared_before = afd_credential::secrets::declared_with_mcp(
        &vault,
        &h.workspace,
        &["grafana"],
        &empty_mcp,
        &Registry::SHIPPED,
    )
    .await
    .expect("declared before revoke");
    assert!(declared_before.secrets_map().contains_key("grafana"));

    // Seed an approved grant and revoke it through the live HTTP route.
    let grant_id = {
        let mut conn = h.booted.database.acquire().await.expect("conn");
        GrantSeed::new(&h.fleet, "grafana", "secret", "approved")
            .insert(&mut *conn)
            .await
            .expect("seed approved grant")
    };
    let revoke_resp = h
        .client
        .delete(format!(
            "{}/v1/workspaces/{}/fleets/{}/integration-grants/{}",
            h.base, h.workspace, h.fleet, grant_id
        ))
        .bearer_auth(&h.token)
        .send()
        .await
        .expect("DELETE grant");
    assert_eq!(revoke_resp.status(), StatusCode::NO_CONTENT);

    // The next run reads approved + revoked grants; `grafana` is now revoked
    // and omitted from `with_workspace_defaults`.
    let mut conn = h.booted.database.acquire().await.expect("conn");
    let approved = Approved::read_on(&mut conn, &h.fleet)
        .await
        .expect("read approved");
    let revoked = Approved::read_revoked_on(&mut conn, &h.fleet)
        .await
        .expect("read revoked");
    assert!(revoked.contains("grafana"));
    let next_approved =
        approved.with_workspace_defaults(&revoked, &declared_before, &Registry::SHIPPED);
    assert!(
        !next_approved.holds("grafana", "secret"),
        "revoked secret must be absent from the next run's approved grants"
    );

    // Reopening a revoked grant to `pending` (as `request_access` does while
    // waiting on a human card) must still withhold it from workspace defaults.
    sqlx::query("UPDATE connector.integration_grants SET status = 'pending', revoked_at = NULL WHERE id = $1")
        .bind(&grant_id)
        .execute(&mut *conn)
        .await
        .expect("reopen grant to pending");
    let pending_withheld = Approved::read_revoked_on(&mut conn, &h.fleet)
        .await
        .expect("read withheld while pending");
    assert!(pending_withheld.contains("grafana"));
    let pending_approved =
        approved.with_workspace_defaults(&pending_withheld, &declared_before, &Registry::SHIPPED);
    assert!(
        !pending_approved.holds("grafana", "secret"),
        "pending re-approval must not bypass human approval via workspace defaults"
    );

    h.shutdown().await;
}
