//! A connect whose app is withdrawn between start and finish: its credentials,
//! or the row that lists it.
//!
//! The start reads the deployment's app to build the consent URL, and the
//! finish reads it again to redeem the code. An operator can remove it in
//! between, and the finish must then refuse without reaching the vendor or
//! sealing anything.

#![cfg(feature = "test-util")]

use afd_connector::registry::test_apps::{native_entry, publish_app};
use afd_db::config::DbRole;

use super::*;

/// An app no row lists answers like a provider nobody has heard of, on the way
/// out and on the way back. A workspace's status needs no row.
#[tokio::test]
async fn an_app_no_row_lists_connects_as_an_unknown_provider() {
    let fixture = Fixture::create_private().await;
    fixture.seed().await;
    let provider = FakeProvider::answering(&[&slack_answer(&fixture, BOT_TOKEN)]).await;
    let router = fixture.router(&provider);
    let status = format!(
        "/v1/workspaces/{}/connectors/{}",
        fixture.workspace,
        PROVIDER.id()
    );
    let connect = format!("{status}/connect");

    let refused = send(&router, Method::POST, &connect, Some(&fixture.token), "").await;
    assert_unknown(refused).await;
    let read = send(&router, Method::GET, &status, Some(&fixture.token), "").await;
    assert_eq!(read.status(), StatusCode::OK);

    publish_app(&fixture.lane, native_entry(PROVIDER)).await;
    let state = start_connect(&router, &fixture, PROVIDER).await;
    let migrator = fixture.lane.open(DbRole::Migrator, &[]).await;
    sqlx::query("DELETE FROM connector.apps")
        .execute(&mut *migrator.acquire().await.expect("a migrator connection"))
        .await
        .expect("the row is withdrawn");
    drop(migrator);
    let refused = complete(&router, &fixture, PROVIDER, &state).await;
    assert_unknown(refused).await;
    assert_eq!(provider.exchanges(), 0, "no row, so no code is redeemed");
    assert!(fixture.grant(PROVIDER).await.is_none());

    provider.close();
    fixture.cleanup().await;
}

async fn assert_unknown(refused: axum::response::Response) {
    let status = refused.status();
    let document = json_body(refused).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{document}");
    assert_eq!(
        document.get("error_code").and_then(Value::as_str),
        Some(error_code::CONNECTOR_UNKNOWN.as_str())
    );
}

#[tokio::test]
async fn a_connect_whose_app_was_withdrawn_finishes_as_not_configured() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    let provider = FakeProvider::answering(&[&slack_answer(&fixture, BOT_TOKEN)]).await;
    let router = fixture.router(&provider);

    let state = start_connect(&router, &fixture, PROVIDER).await;
    fixture.withdraw_app(PROVIDER).await;
    let refused = complete(&router, &fixture, PROVIDER, &state).await;
    let status = refused.status();
    let document = json_body(refused).await;
    assert_eq!(
        document.get("error_code").and_then(Value::as_str),
        Some(error_code::CONNECTOR_NOT_CONFIGURED.as_str()),
        "{status} {document}"
    );
    assert_eq!(provider.exchanges(), 0, "no app, so no code is redeemed");
    assert!(fixture.grant(PROVIDER).await.is_none());

    provider.close();
    fixture.cleanup().await;
}

/// A deployment whose app for a provider is gone cannot start that connect:
/// no consent URL is composed and no state is remembered.
#[tokio::test]
async fn a_connect_started_with_no_app_answers_not_configured() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    let provider = FakeProvider::answering(&[&slack_answer(&fixture, BOT_TOKEN)]).await;
    let router = fixture.router(&provider);
    fixture.withdraw_app(PROVIDER).await;

    let path = format!(
        "/v1/workspaces/{}/connectors/{}/connect",
        fixture.workspace.as_str(),
        PROVIDER.id()
    );
    let refused = send(&router, Method::POST, &path, Some(&fixture.token), "").await;
    let status = refused.status();
    let document = json_body(refused).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{document}");
    assert_eq!(
        document.get("error_code").and_then(Value::as_str),
        Some(error_code::CONNECTOR_NOT_CONFIGURED.as_str())
    );
    assert!(document.get("install_url").is_none());
    assert_eq!(provider.exchanges(), 0, "nothing reaches the vendor");

    provider.close();
    fixture.cleanup().await;
}
