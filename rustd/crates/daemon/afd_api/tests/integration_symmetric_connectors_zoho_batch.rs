//! Zoho Desk inbound batch array truncation and partial-drop integration proof.
#![cfg(feature = "test-util")]

use af_crypto::signature::testing::Rs256Signer;
use afd_connector::Provider;
use afd_db::test_util::mint_id;
use http::StatusCode;
use serde_json::{Value, json};

use super::integration_symmetric_connectors::SymmetricFixture;
use super::integration_symmetric_connectors_zoho_jwks::{
    post_zoho_jwt, sign_zoho_jwt, start_zoho_jwks_fixture,
};

async fn seed_zoho_fixture(jwks_origin: &str) -> (SymmetricFixture, String, String, axum::Router) {
    let fixture = SymmetricFixture::create().await;
    fixture.seed().await;
    let org = format!("zoho-batch-{}", mint_id());
    let hook_id = "zoho-batch-hook";
    fixture
        .seed_install_with_metadata(
            Provider::Zoho,
            &org,
            &["Ticket_Add"],
            json!({ "webhook_id": hook_id, "api_domain": "https://desk.zoho.com" }),
        )
        .await;
    let router = fixture.router_with_connector_endpoint(jwks_origin.to_owned());
    (fixture, org, hook_id.to_owned(), router)
}

fn mixed_zoho_batch(org: &str) -> String {
    let mut items = vec![json!({
        "orgId": org,
        "eventType": "Ticket_Add",
        "payload": { "id": "tk-mixed", "subject": "Mixed batch survivor" }
    })];
    items.resize_with(65, || {
        json!({
            "orgId": org,
            "eventType": "Ticket_Delete",
            "payload": { "id": "tk-ignored" }
        })
    });
    Value::Array(items).to_string()
}

#[tokio::test]
async fn integration_zoho_batch_truncation_and_partial_drop_accepts_valid_items() {
    af_core::test_util::trace::install_subscriber();
    let signer = Rs256Signer::generate();
    let (origin, jwks_server) = start_zoho_jwks_fixture(&signer, "zoho-batch-k1", None).await;
    let (fixture, org, hook_id, router) = seed_zoho_fixture(&origin).await;
    let jwt = sign_zoho_jwt(&signer, "zoho-batch-k1", &org, &hook_id, 60_000);

    let single = json!([{
        "orgId": org,
        "eventType": "Ticket_Add",
        "payload": { "id": "tk-single", "subject": "Single item array" }
    }])
    .to_string();
    for body in [single, mixed_zoho_batch(&org)] {
        let resp = post_zoho_jwt(&router, &org, &jwt, &body).await;
        assert_eq!(resp.status(), StatusCode::OK);
    }

    let rows = fixture.turns_reply_rows().await;
    assert_eq!(rows.len(), 2);
    assert!(
        rows.first()
            .and_then(|r| r.1.as_deref())
            .is_some_and(|a| a.contains("tk-single"))
    );
    assert!(
        rows.get(1)
            .and_then(|r| r.1.as_deref())
            .is_some_and(|a| a.contains("tk-mixed"))
    );
    jwks_server.abort();
    fixture.cleanup().await;
}
