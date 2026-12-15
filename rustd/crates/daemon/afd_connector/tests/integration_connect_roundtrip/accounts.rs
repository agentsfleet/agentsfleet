//! An OAuth callback must persist the discovered vendor account beside its workspace grant.
use super::*;
use axum::{
    Json, Router,
    routing::{get, post},
};
use serde_json::json;

async fn token() -> Json<serde_json::Value> {
    Json(
        json!({"access_token":"temporary", "refresh_token":"renewable", "expires_in":3600,
        "api_domain":"https://desk.zoho.eu"}),
    )
}

#[tokio::test]
async fn linear_and_zoho_callbacks_bind_the_verified_account_to_the_connecting_workspace() {
    let linear_org = mint_id().as_str().to_owned();
    let zoho_org = mint_id().as_str().to_owned();
    let linear_response = json!({"data": {"viewer": {"organization": {"id": linear_org}}}});
    let zoho_response = json!({"data": [{"id": zoho_org}]});
    let app = Router::new()
        .route("/", post(token))
        .route("/graphql", post(async move || Json(linear_response)))
        .route(
            "/api/v1/organizations",
            get(async move || Json(zoho_response)),
        )
        .route(
            "/api/v1/webhooks",
            post(async || Json(json!({"id":"hook-17"}))),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let origin = format!("http://{}", listener.local_addr().expect("bound port"));
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let round = Round::over(TestDatabase::shared(), &origin).await;
    for (provider, account) in [(Provider::Linear, linear_org), (Provider::Zoho, zoho_org)] {
        cases::connect_provider(&round, provider, Some("eu")).await;
        let handle = round
            .grants()
            .grant_handle(&round.workspace, provider)
            .await
            .expect("read vault")
            .expect("landed grant");
        assert_eq!(handle.field("refresh_token"), Some("renewable"));
        assert!(handle.direct_token().is_none());
        let routed: Uuid7 = sqlx::query_scalar(
            "SELECT workspace_id FROM connector.installs WHERE provider = $1 AND external_account_id = $2")
            .bind(provider.id()).bind(&account)
            .fetch_one(&mut *round.database.acquire().await.expect("connection")).await.expect("account routing");
        assert_eq!(routed, round.workspace);
        if provider == Provider::Zoho {
            assert_eq!(
                handle.field("accounts_base"),
                Some("https://accounts.zoho.eu")
            );
            assert_eq!(handle.field("api_domain"), Some("https://desk.zoho.eu"));
            assert_eq!(handle.field("org_id"), Some(account.as_str()));
            let mut webhook_id = None;
            for _ in 0..100 {
                let current = round
                    .grants()
                    .grant_handle(&round.workspace, provider)
                    .await
                    .expect("read vault")
                    .expect("landed grant");
                if let Some(found) = current.field("webhook_id") {
                    webhook_id = Some(found.to_owned());
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            assert_eq!(webhook_id.as_deref(), Some("hook-17"));
        }
    }
    server.abort();
    round.cleanup().await;
}
