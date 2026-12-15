//! Integration proofs for Linear, Jira, and Zoho Desk signed inbound events
//! (`M269_002` §1 Dimensions 1.1, 1.2, and 1.3).

#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use af_core::id::Uuid7;
use af_webhook::Scheme;
use afd_connector::Provider;
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, UserSeed, WorkspaceSeed, mint_id};
use afd_vault::{SecretBody, SecretName};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::harness;
use crate::harness::webhook::{name, signature};
use crate::harness::{json_body, send_with_headers};

struct SymmetricFixture {
    lane: TestDatabase,
    database: Db,
    tenant: Uuid7,
    admin: Uuid7,
    workspace: Uuid7,
    user: Uuid7,
    fleet: Uuid7,
    subject: String,
}

impl SymmetricFixture {
    async fn create() -> Self {
        let lane = TestDatabase::shared();
        Self {
            database: lane.open(DbRole::Api, &[]).await,
            tenant: mint_id(),
            admin: mint_id(),
            workspace: mint_id(),
            user: mint_id(),
            fleet: mint_id(),
            subject: format!("user_symmetric_connectors_{}", mint_id()),
            lane,
        }
    }

    async fn seed(&self) {
        let mut conn = self.database.acquire().await.expect("db conn");
        TenantSeed::new(&self.tenant)
            .name("Symmetric connectors")
            .insert(&mut *conn)
            .await
            .expect("tenant seeds");
        WorkspaceSeed::new(&self.admin, &self.tenant)
            .name("platform-admin")
            .insert(&mut *conn)
            .await
            .expect("admin workspace seeds");
        WorkspaceSeed::new(&self.workspace, &self.tenant)
            .name("tenant-ws")
            .insert(&mut *conn)
            .await
            .expect("workspace seeds");
        UserSeed::new(&self.user, &self.tenant, &self.subject, "sym@example.test")
            .insert(&mut *conn)
            .await
            .expect("user seeds");
        FleetSeed::new(&self.fleet, &self.workspace, &self.tenant, "active")
            .name("ticket-hound")
            .insert(&mut *conn)
            .await
            .expect("fleet seeds");
    }

    async fn seal(&self, workspace: &Uuid7, key: &str, body: &str) {
        let raw = serde_json::value::RawValue::from_string(body.to_owned()).expect("json body");
        let vault = harness::vault(self.database.clone());
        vault
            .create(
                workspace,
                &SecretName::parse(key).expect("secret name"),
                &SecretBody::parse(&raw).expect("secret body"),
                jiff::Timestamp::from_second(harness::frozen_unix_seconds()).expect("frozen ts"),
            )
            .await
            .expect("vault seals");
    }

    async fn seed_install_and_trigger(
        &self,
        provider: Provider,
        account_id: &str,
        events: &[&str],
    ) {
        let mut conn = self.database.acquire().await.expect("db conn");
        sqlx::query(
            "INSERT INTO connector.installs (id, provider, external_account_id, workspace_id, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, NOW(), NOW())",
        )
        .bind(mint_id())
        .bind(provider.id())
        .bind(account_id)
        .bind(&self.workspace)
        .execute(&mut *conn)
        .await
        .expect("install inserts");

        let events_owned: Vec<String> = events.iter().map(|e| (*e).to_owned()).collect();
        sqlx::query(
            "INSERT INTO fleet.triggers (id, fleet_id, workspace_id, trigger_type, source, events, created_at) \
             VALUES ($1, $2, $3, 'app_event', $4, $5, NOW())",
        )
        .bind(mint_id())
        .bind(&self.fleet)
        .bind(&self.workspace)
        .bind(provider.id())
        .bind(&events_owned)
        .execute(&mut *conn)
        .await
        .expect("trigger inserts");
    }

    async fn seed_shadow_subscriber(&self, provider: Provider, events: &[&str]) {
        let shadow_fleet = mint_id();
        let mut conn = self.database.acquire().await.expect("db conn");
        FleetSeed::new(&shadow_fleet, &self.workspace, &self.tenant, "active")
            .name("ticket-shadow")
            .insert(&mut *conn)
            .await
            .expect("shadow fleet seeds");
        let events_owned: Vec<String> = events.iter().map(|e| (*e).to_owned()).collect();
        sqlx::query(
            "INSERT INTO fleet.triggers (id, fleet_id, workspace_id, trigger_type, source, events, created_at) \
             VALUES ($1, $2, $3, 'app_event', $4, $5, NOW())",
        )
        .bind(mint_id())
        .bind(&shadow_fleet)
        .bind(&self.workspace)
        .bind(provider.id())
        .bind(&events_owned)
        .execute(&mut *conn)
        .await
        .expect("shadow trigger inserts");
    }

    async fn turns_reply_rows(&self) -> Vec<(Option<String>, Option<String>)> {
        let mut conn = self.database.acquire().await.expect("db conn");
        sqlx::query_as(
            "SELECT reply_provider, reply_address FROM loops.active_turns WHERE fleet_id = $1 ORDER BY created_at ASC",
        )
        .bind(&self.fleet)
        .fetch_all(&mut *conn)
        .await
        .expect("inbox rows")
    }

    fn router(&self) -> axum::Router {
        harness::Fleet::live(
            self.database.clone(),
            &self.subject,
            afd_auth::scope::ScopeSet::from_scopes(&afd_auth::scope::Scope::ALL),
        )
        .with_platform_admin(self.admin.clone())
        .router()
    }

    async fn cleanup(self) {
        let mut conn = self.database.acquire().await.expect("db conn");
        sqlx::query("DELETE FROM vault.secrets WHERE workspace_id IN ($1, $2)")
            .bind(&self.admin)
            .bind(&self.workspace)
            .execute(&mut *conn)
            .await
            .expect("vault cleans up");
        sqlx::query("DELETE FROM identity.tenants WHERE id = $1")
            .bind(&self.tenant)
            .execute(&mut *conn)
            .await
            .expect("tenant cascades");
        drop(conn);
        drop(self.database);
        drop(self.lane);
    }
}

async fn post_signed(
    router: &axum::Router,
    provider: Provider,
    scheme: Scheme,
    secret: &[u8],
    body: &str,
) -> axum::response::Response {
    let sig = signature(scheme, secret, body.as_bytes());
    let path = format!("/v1/connectors/{}/events", provider.id());
    send_with_headers(
        router,
        Method::POST,
        &path,
        None,
        body,
        &[(name(scheme.signature_header()), sig.as_str())],
    )
    .await
}

/// Dimension 1.1: signed Linear `Issue` event wakes subscribed fleet once with
/// `reply_provider = "linear"`, forged signature returns 401, duplicate event
/// ID replays idempotently, and bot's own comment echo is dropped.
#[tokio::test]
async fn integration_linear_inbound_event_and_replay() {
    let fixture = SymmetricFixture::create().await;
    fixture.seed().await;
    let secret = b"linear-signing-secret-fixture";
    fixture
        .seal(
            &fixture.admin,
            &Provider::Linear.app_key(),
            r#"{"client_id":"cid","client_secret":"csec","signing_secret":"linear-signing-secret-fixture"}"#,
        )
        .await;
    let org_id = format!("lin-org-{}", mint_id());
    fixture
        .seed_install_and_trigger(Provider::Linear, &org_id, &["Issue", "Comment"])
        .await;
    fixture
        .seed_shadow_subscriber(Provider::Linear, &["Issue", "Comment"])
        .await;

    let router = fixture.router();
    let body = json!({
        "organizationId": org_id,
        "type": "Issue",
        "action": "create",
        "webhookId": "wh-lin-1",
        "data": { "id": "iss-lin-42", "identifier": "ENG-42", "title": "Fix checkout" }
    })
    .to_string();

    let forged = post_signed(
        &router,
        Provider::Linear,
        Scheme::BodyHexBare,
        b"wrong",
        &body,
    )
    .await;
    assert_eq!(forged.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(fixture.turns_reply_rows().await.len(), 0);

    let accepted = post_signed(
        &router,
        Provider::Linear,
        Scheme::BodyHexBare,
        secret,
        &body,
    )
    .await;
    assert_eq!(accepted.status(), StatusCode::OK);
    let doc = json_body(accepted).await;
    assert_eq!(doc.get("replayed").and_then(Value::as_bool), Some(false));
    let first_turn_id = doc.get("turn_id").and_then(Value::as_str).expect("turn_id");

    let rows = fixture.turns_reply_rows().await;
    assert_eq!(rows.len(), 1);
    let first = rows.first().expect("one admitted turn");
    assert_eq!(first.0.as_deref(), Some("linear"));
    assert!(first.1.as_deref().is_some_and(|a| a.contains("iss-lin-42")));

    let replayed = post_signed(
        &router,
        Provider::Linear,
        Scheme::BodyHexBare,
        secret,
        &body,
    )
    .await;
    assert_eq!(replayed.status(), StatusCode::OK);
    let replay_doc = json_body(replayed).await;
    assert_eq!(
        replay_doc.get("replayed").and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        replay_doc.get("turn_id").and_then(Value::as_str),
        Some(first_turn_id)
    );
    assert_eq!(fixture.turns_reply_rows().await.len(), 1);

    let echo = json!({
        "organizationId": org_id,
        "type": "Comment",
        "action": "create",
        "webhookId": "wh-lin-echo",
        "data": {
            "id": "c-1",
            "issueId": "iss-lin-42",
            "body": "Acknowledged. <!-- agentsfleet:turn:01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e9f -->"
        }
    })
    .to_string();
    let dropped = post_signed(
        &router,
        Provider::Linear,
        Scheme::BodyHexBare,
        secret,
        &echo,
    )
    .await;
    assert_eq!(dropped.status(), StatusCode::OK);
    let drop_doc = json_body(dropped).await;
    assert_eq!(
        drop_doc.get("ignored").and_then(Value::as_str),
        Some("self_authored_comment")
    );
    assert_eq!(fixture.turns_reply_rows().await.len(), 1);

    fixture.cleanup().await;
}

async fn post_jira_signed(
    router: &axum::Router,
    path: &str,
    secret: &[u8],
    body: &str,
) -> axum::response::Response {
    let sig = signature(Scheme::JiraHub, secret, body.as_bytes());
    let header = (name(Scheme::JiraHub.signature_header()), sig.as_str());
    send_with_headers(router, Method::POST, path, None, body, &[header]).await
}

/// Dimension 1.2: signed Jira and Zoho events verified against per-workspace
/// vault secrets wake subscribed fleets with `reply_provider` and
/// `reply_address` populated; forged signatures return 401.
#[tokio::test]
async fn integration_jira_and_zoho_inbound_events() {
    let fixture = SymmetricFixture::create().await;
    fixture.seed().await;

    let jira_secret = b"jira-workspace-webhook-secret";
    let jira_cloud = format!("cloud-jira-{}", mint_id());
    let jira_grant = format!(
        r#"{{"integration":"jira","refresh_token":"rt","cloud_id":"{jira_cloud}","webhook_signing_secret":"jira-workspace-webhook-secret"}}"#
    );
    fixture
        .seal(&fixture.workspace, Provider::Jira.grant_key(), &jira_grant)
        .await;
    fixture
        .seed_install_and_trigger(Provider::Jira, &jira_cloud, &["issue_created"])
        .await;

    let zoho_secret = b"zoho-workspace-webhook-secret";
    let zoho_org = format!("zoho-org-{}", mint_id());
    let zoho_grant = format!(
        r#"{{"integration":"zoho","refresh_token":"rt","org_id":"{zoho_org}","webhook_signing_secret":"zoho-workspace-webhook-secret"}}"#
    );
    fixture
        .seal(&fixture.workspace, Provider::Zoho.grant_key(), &zoho_grant)
        .await;
    fixture
        .seed_install_and_trigger(Provider::Zoho, &zoho_org, &["Ticket_Add"])
        .await;

    let router = fixture.router();
    let jira_body = json!({
        "webhookEvent": "jira:issue_created",
        "issue": { "key": "OPS-99", "fields": { "summary": "DB failover" } }
    })
    .to_string();
    let jira_path = format!("/v1/connectors/jira/events?account_id={jira_cloud}");
    let forged = post_jira_signed(&router, &jira_path, b"wrong", &jira_body).await;
    assert_eq!(forged.status(), StatusCode::UNAUTHORIZED);

    let unknown_path = "/v1/connectors/jira/events?account_id=unmapped-cloud";
    let unknown = post_jira_signed(&router, unknown_path, b"wrong", &jira_body).await;
    assert_eq!(unknown.status(), StatusCode::UNAUTHORIZED);

    let ok_jira = post_jira_signed(&router, &jira_path, jira_secret, &jira_body).await;
    assert_eq!(ok_jira.status(), StatusCode::OK);

    let zoho_body = json!([
        {
            "orgId": zoho_org,
            "eventType": "Ticket_Add",
            "payload": { "id": "tk-501", "subject": "Billing question" }
        },
        {
            "orgId": zoho_org,
            "eventType": "Ticket_Add",
            "payload": { "id": "tk-502", "subject": "Second batched ticket" }
        }
    ])
    .to_string();
    let ok_zoho = post_signed(
        &router,
        Provider::Zoho,
        Scheme::ZohoDesk,
        zoho_secret,
        &zoho_body,
    )
    .await;
    assert_eq!(ok_zoho.status(), StatusCode::OK);

    let rows = fixture.turns_reply_rows().await;
    assert_eq!(rows.len(), 3);
    let expected = [("jira", "OPS-99"), ("zoho", "tk-501"), ("zoho", "tk-502")];
    for ((provider, needle), row) in expected.into_iter().zip(rows.iter()) {
        assert_eq!(row.0.as_deref(), Some(provider));
        assert!(row.1.as_deref().is_some_and(|a| a.contains(needle)));
    }

    fixture.cleanup().await;
}

#[tokio::test]
async fn signed_linear_events_without_a_matching_subscription_open_no_turns() {
    let fixture = SymmetricFixture::create().await;
    fixture.seed().await;
    let secret = "linear-drop-fixture";
    fixture
        .seal(
            &fixture.admin,
            &Provider::Linear.app_key(),
            &json!({"client_id":"cid","client_secret":"fixture","signing_secret":secret})
                .to_string(),
        )
        .await;
    let organization = mint_id();
    fixture
        .seed_install_and_trigger(Provider::Linear, organization.as_str(), &["Comment"])
        .await;
    let router = fixture.router();
    let issue = |org: &str| {
        json!({
        "organizationId":org, "type":"Issue","action":"create","data":{"id":"issue-44","title":"checkout"}
    }).to_string()
    };
    let cases = [
        ("{".to_owned(), "unreadable_body"),
        (json!({"organizationId":organization.as_str(),"type":"Cycle","action":"create","data":{}}).to_string(), "unsupported_event"),
        (issue(mint_id().as_str()), "account_not_mapped"),
        (issue(organization.as_str()), af_core::error_code::WEBHOOK_SUBSCRIPTION_NOT_FOUND.as_str()),
    ];
    for (body, reason) in cases {
        let response = post_signed(
            &router,
            Provider::Linear,
            Scheme::BodyHexBare,
            secret.as_bytes(),
            &body,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            json_body(response)
                .await
                .get("ignored")
                .and_then(Value::as_str),
            Some(reason)
        );
    }
    assert_eq!(fixture.turns_reply_rows().await.len(), 0);
    fixture.cleanup().await;
}

#[tokio::test]
async fn integration_zoho_batch_truncation_and_partial_drop_accepts_valid_items() {
    af_core::test_util::trace::install_subscriber();
    let fixture = SymmetricFixture::create().await;
    fixture.seed().await;

    let zoho_secret = b"zoho-batch-webhook-secret";
    let zoho_org = format!("zoho-batch-{}", mint_id());
    let zoho_grant = format!(
        r#"{{"integration":"zoho","refresh_token":"rt","org_id":"{zoho_org}","webhook_signing_secret":"zoho-batch-webhook-secret"}}"#
    );
    fixture
        .seal(&fixture.workspace, Provider::Zoho.grant_key(), &zoho_grant)
        .await;
    fixture
        .seed_install_and_trigger(Provider::Zoho, &zoho_org, &["Ticket_Add"])
        .await;

    let router = fixture.router();
    let single_body = json!([{
        "orgId": zoho_org,
        "eventType": "Ticket_Add",
        "payload": { "id": "tk-single", "subject": "Single item array" }
    }])
    .to_string();
    let single_ok = post_signed(
        &router,
        Provider::Zoho,
        Scheme::ZohoDesk,
        zoho_secret,
        &single_body,
    )
    .await;
    assert_eq!(single_ok.status(), StatusCode::OK);

    let mut items = vec![json!({
        "orgId": zoho_org,
        "eventType": "Ticket_Add",
        "payload": { "id": "tk-mixed", "subject": "Mixed batch survivor" }
    })];
    items.resize_with(65, || {
        json!({
            "orgId": zoho_org,
            "eventType": "Ticket_Delete",
            "payload": { "id": "tk-ignored" }
        })
    });
    let mixed_body = Value::Array(items).to_string();
    let mixed_ok = post_signed(
        &router,
        Provider::Zoho,
        Scheme::ZohoDesk,
        zoho_secret,
        &mixed_body,
    )
    .await;
    assert_eq!(mixed_ok.status(), StatusCode::OK);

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
