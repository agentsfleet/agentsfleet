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

async fn start_vendor_fixture(
    linear_org: String,
    zoho_org: String,
) -> (String, tokio::task::JoinHandle<std::io::Result<()>>) {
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
    (origin, server)
}

#[tokio::test]
async fn linear_and_zoho_callbacks_bind_the_verified_account_to_the_connecting_workspace() {
    let linear_org = mint_id().as_str().to_owned();
    let zoho_org = mint_id().as_str().to_owned();
    let (origin, server) = start_vendor_fixture(linear_org.clone(), zoho_org.clone()).await;
    let round = Round::over(TestDatabase::shared(), &origin).await;
    for (provider, account) in [(Provider::Linear, linear_org), (Provider::Zoho, zoho_org)] {
        cases::connect_provider(&round, provider, Some("eu")).await;
        if provider == Provider::Zoho {
            round.connectors.shutdown_webhooks().await;
        }
        let handle = round
            .grants()
            .grant_handle(&round.workspace, provider)
            .await
            .expect("read vault")
            .expect("landed grant");
        assert_eq!(handle.field("refresh_token"), Some("renewable"));
        assert!(handle.direct_token().is_none());
        let routed: Uuid7 = sqlx::query_scalar(
            "SELECT workspace_id FROM connector.installs WHERE provider = $1 AND external_account_id = $2",
        )
        .bind(provider.id())
        .bind(&account)
        .fetch_one(&mut *round.database.acquire().await.expect("connection"))
        .await
        .expect("account routing");
        assert_eq!(routed, round.workspace);
        if provider == Provider::Zoho {
            assert_eq!(
                handle.field("accounts_base"),
                Some("https://accounts.zoho.eu")
            );
            assert_eq!(handle.field("api_domain"), Some("https://desk.zoho.eu"));
            assert_eq!(handle.field("org_id"), Some(account.as_str()));
            assert_eq!(handle.field("webhook_id"), Some("hook-17"));
        }
    }
    server.abort();
    round.cleanup().await;
}

struct JiraOrphanFixture {
    origin: String,
    entered: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
    unreg: Arc<std::sync::atomic::AtomicBool>,
    server: tokio::task::JoinHandle<std::io::Result<()>>,
}

fn jira_orphan_router(
    cloud_id: &str,
    entered: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
    unreg: Arc<std::sync::atomic::AtomicBool>,
) -> Router {
    use axum::http::StatusCode;
    use std::sync::atomic::Ordering;

    let site = json!([{"id": cloud_id, "url": "https://site.atlassian.net", "name": "Site"}]);
    let hook = format!("/ex/jira/{cloud_id}/rest/api/3/webhook");
    Router::new()
        .route("/", post(token))
        .route(
            "/oauth/token/accessible-resources",
            get(async move || Json(site)),
        )
        .route(
            &hook,
            post(move || {
                let (e, r) = (Arc::clone(&entered), Arc::clone(&release));
                async move {
                    e.notify_one();
                    r.notified().await;
                    Json(json!({"webhookRegistrationResult":[{"createdWebhookId":91}]}))
                }
            })
            .delete(move || {
                let u = Arc::clone(&unreg);
                async move {
                    u.store(true, Ordering::SeqCst);
                    StatusCode::NO_CONTENT
                }
            }),
        )
}

async fn start_jira_orphan_fixture(cloud_id: &str) -> JiraOrphanFixture {
    use std::sync::atomic::AtomicBool;
    use tokio::sync::Notify;

    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let unreg = Arc::new(AtomicBool::new(false));
    let app = jira_orphan_router(
        cloud_id,
        Arc::clone(&entered),
        Arc::clone(&release),
        Arc::clone(&unreg),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let origin = format!("http://{}", listener.local_addr().expect("addr"));
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    JiraOrphanFixture {
        origin,
        entered,
        release,
        unreg,
        server,
    }
}

#[tokio::test]
async fn jira_orphan_webhook_is_unregistered_when_install_is_removed_mid_flight() {
    use std::sync::atomic::Ordering;

    let cloud_id = mint_id().as_str().to_owned();
    let fixture = start_jira_orphan_fixture(&cloud_id).await;
    let round = Round::over(TestDatabase::shared(), &fixture.origin).await;
    cases::connect_provider(&round, Provider::Jira, None).await;
    fixture.entered.notified().await;
    sqlx::query("DELETE FROM connector.installs WHERE workspace_id = $1 AND provider = $2")
        .bind(&round.workspace)
        .bind(Provider::Jira.id())
        .execute(&mut *round.database.acquire().await.expect("connection"))
        .await
        .expect("delete install mid-flight");
    fixture.release.notify_one();
    round.connectors.shutdown_webhooks().await;
    assert!(
        fixture.unreg.load(Ordering::SeqCst),
        "orphaned Jira webhook must be unregistered when install row is gone"
    );
    fixture.server.abort();
    round.cleanup().await;
}
