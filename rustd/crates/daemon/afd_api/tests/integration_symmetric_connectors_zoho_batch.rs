//! Zoho Desk inbound batch array truncation and partial-drop integration proof.
#![cfg(feature = "test-util")]

use af_webhook::Scheme;
use afd_connector::Provider;
use afd_db::test_util::mint_id;
use http::StatusCode;
use serde_json::{Value, json};

use super::integration_symmetric_connectors::{SymmetricFixture, post_signed};

async fn seed_zoho_fixture(secret: &str) -> (SymmetricFixture, String) {
    let fixture = SymmetricFixture::create().await;
    fixture.seed().await;
    let org = format!("zoho-batch-{}", mint_id());
    let grant = format!(
        r#"{{"integration":"zoho","refresh_token":"rt","org_id":"{org}","webhook_signing_secret":"{secret}"}}"#
    );
    fixture
        .seal(&fixture.workspace, Provider::Zoho.grant_key(), &grant)
        .await;
    fixture
        .seed_install_and_trigger(Provider::Zoho, &org, &["Ticket_Add"])
        .await;
    (fixture, org)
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
    let secret = "zoho-batch-webhook-secret";
    let (fixture, org) = seed_zoho_fixture(secret).await;
    let router = fixture.router();

    let single = json!([{
        "orgId": org,
        "eventType": "Ticket_Add",
        "payload": { "id": "tk-single", "subject": "Single item array" }
    }])
    .to_string();
    for body in [single, mixed_zoho_batch(&org)] {
        let resp = post_signed(
            &router,
            Provider::Zoho,
            Scheme::ZohoDesk,
            secret.as_bytes(),
            &body,
        )
        .await;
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
    fixture.cleanup().await;
}
