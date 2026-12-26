//! Restricted secret exclusion from the next run over the booted
//! `agentsfleetd` HTTP plane and live Postgres, plus restoration via
//! `DELETE .../access-restrictions/{id}`.

use std::sync::Arc;

use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use afd_credential::secrets::Registry;
use afd_fleet::policy::access::Restrictions;
use afd_vault::Vault;
use axum::http::StatusCode;
use serde_json::{Value, json};

use super::GOOD_KEK;
use super::sign_in::Harness;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_revoked_secret_absent_from_next_run() {
    let h = Harness::start().await;

    let created = h
        .post_secret(&json!({
            "name": "grafana",
            "kind": "custom_secret",
            "data": { "token": "glsa-revoke-fixture", "host": "randy.grafana.net" }
        }))
        .await;
    assert_eq!(created.status(), StatusCode::CREATED);

    let created_other = h
        .post_secret(&json!({
            "name": "datadog",
            "kind": "custom_secret",
            "data": { "token": "dd-revoke-fixture", "host": "api.datadoghq.com" }
        }))
        .await;
    assert_eq!(created_other.status(), StatusCode::CREATED);

    let kek = Arc::new(Kek::from_hex(GOOD_KEK).expect("kek"));
    let vault = Vault::new(h.booted.database.clone(), kek, Entropy::new());
    let empty_mcp = std::collections::BTreeSet::new();
    let declared_before = afd_credential::secrets::declared_with_mcp(
        &vault,
        &h.workspace,
        &["grafana", "datadog"],
        &empty_mcp,
        &Registry::SHIPPED,
    )
    .await
    .expect("declared before restrict");
    assert!(declared_before.secrets_map().contains_key("grafana"));
    assert!(declared_before.secrets_map().contains_key("datadog"));

    // Restrict `grafana` on this fleet through the live HTTP route.
    let restrict_resp = h
        .client
        .post(format!(
            "{}/v1/workspaces/{}/fleets/{}/access-restrictions",
            h.base, h.workspace, h.fleet
        ))
        .bearer_auth(&h.token)
        .json(&json!({ "namespace": "vault", "name": "grafana" }))
        .send()
        .await
        .expect("POST access-restriction");
    assert_eq!(restrict_resp.status(), StatusCode::CREATED);
    let restriction_doc: Value = restrict_resp.json().await.expect("restriction JSON");
    let restriction_id = restriction_doc
        .get("id")
        .and_then(Value::as_str)
        .expect("restriction id");

    // The next run reads `fleet.access_restrictions`: `grafana` is restricted
    // while `datadog` remains inherited by default.
    let mut conn = h.booted.database.acquire().await.expect("conn");
    let restrictions = Restrictions::read_on(&mut conn, &h.fleet)
        .await
        .expect("read restrictions");
    assert!(
        restrictions.is_vault_restricted("grafana"),
        "restricted secret must be excluded from the next run"
    );
    assert!(
        !restrictions.is_vault_restricted("datadog"),
        "unrestricted workspace secret stays inherited by default"
    );
    drop(conn);

    // Lifting the restriction restores inheritance on subsequent runs.
    let restore_resp = h
        .client
        .delete(format!(
            "{}/v1/workspaces/{}/fleets/{}/access-restrictions/{}",
            h.base, h.workspace, h.fleet, restriction_id
        ))
        .bearer_auth(&h.token)
        .send()
        .await
        .expect("DELETE access-restriction");
    assert_eq!(restore_resp.status(), StatusCode::NO_CONTENT);

    let mut conn = h.booted.database.acquire().await.expect("conn");
    let after = Restrictions::read_on(&mut conn, &h.fleet)
        .await
        .expect("read restrictions after restore");
    assert!(!after.is_vault_restricted("grafana"));

    h.shutdown().await;
}
