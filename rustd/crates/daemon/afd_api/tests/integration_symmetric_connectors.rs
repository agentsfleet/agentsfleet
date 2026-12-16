//! Integration proofs for Linear, Jira, and Zoho Desk signed inbound events
//! (`M269_002` §1 Dimensions 1.1, 1.2, and 1.3).

#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use af_core::id::Uuid7;
use af_crypto::signature::testing::Rs256Signer;
use af_webhook::Scheme;
use afd_connector::Provider;
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, UserSeed, WorkspaceSeed, mint_id};
use afd_vault::{SecretBody, SecretName};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use http::{HeaderName, Method, StatusCode};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use serde_json::{Value, json};

use crate::harness;
use crate::harness::webhook::{name, signature};
use crate::harness::{json_body, send_with_headers};

pub(super) struct SymmetricFixture {
    lane: TestDatabase,
    database: Db,
    tenant: Uuid7,
    admin: Uuid7,
    pub(super) workspace: Uuid7,
    user: Uuid7,
    fleet: Uuid7,
    subject: String,
}

impl SymmetricFixture {
    pub(super) async fn create() -> Self {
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

    pub(super) async fn seed(&self) {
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

    pub(super) async fn seal(&self, workspace: &Uuid7, key: &str, body: &str) {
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

    pub(super) async fn seed_install_and_trigger(
        &self,
        provider: Provider,
        account_id: &str,
        events: &[&str],
    ) {
        self.seed_install_with_metadata(provider, account_id, events, json!({}))
            .await;
    }

    pub(super) async fn seed_install_with_metadata(
        &self,
        provider: Provider,
        account_id: &str,
        events: &[&str],
        metadata: Value,
    ) {
        let mut conn = self.database.acquire().await.expect("db conn");
        sqlx::query(
            "INSERT INTO connector.installs (id, provider, external_account_id, workspace_id, metadata, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, NOW(), NOW())",
        )
        .bind(mint_id())
        .bind(provider.id())
        .bind(account_id)
        .bind(&self.workspace)
        .bind(metadata)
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

    pub(super) async fn turns_reply_rows(&self) -> Vec<(Option<String>, Option<String>)> {
        let mut conn = self.database.acquire().await.expect("db conn");
        sqlx::query_as(
            "SELECT reply_provider, reply_address FROM loops.active_turns WHERE fleet_id = $1 ORDER BY created_at ASC",
        )
        .bind(&self.fleet)
        .fetch_all(&mut *conn)
        .await
        .expect("inbox rows")
    }

    pub(super) fn router(&self) -> axum::Router {
        harness::Fleet::live(
            self.database.clone(),
            &self.subject,
            afd_auth::scope::ScopeSet::from_scopes(&afd_auth::scope::Scope::ALL),
        )
        .with_platform_admin(self.admin.clone())
        .router()
    }

    pub(super) fn router_with_connector_endpoint(&self, endpoint: String) -> axum::Router {
        harness::Fleet::live(
            self.database.clone(),
            &self.subject,
            afd_auth::scope::ScopeSet::from_scopes(&afd_auth::scope::Scope::ALL),
        )
        .with_platform_admin(self.admin.clone())
        .with_connector_endpoint(endpoint)
        .router()
    }

    pub(super) async fn cleanup(self) {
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

pub(super) async fn post_signed(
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

fn jwk_doc(signer: &Rs256Signer, kid: &str) -> String {
    let (modulus, exponent) = signer.public_components();
    let n = URL_SAFE_NO_PAD.encode(modulus);
    let e = URL_SAFE_NO_PAD.encode(exponent);
    format!(
        r#"{{"keys":[{{"kty":"RSA","use":"sig","alg":"RS256","kid":"{kid}","n":"{n}","e":"{e}"}}]}}"#
    )
}

pub(super) async fn start_zoho_jwks_fixture(
    first_signer: &Rs256Signer,
    first_kid: &str,
    rotated: Option<(&Rs256Signer, &str)>,
) -> (String, tokio::task::JoinHandle<std::io::Result<()>>) {
    let doc1 = jwk_doc(first_signer, first_kid);
    let doc2 = rotated.map_or_else(|| doc1.clone(), |(s, k)| jwk_doc(s, k));
    let hits = Arc::new(AtomicUsize::new(0));
    let app = axum::Router::new().route(
        "/.well-known/jwks.json",
        axum::routing::get(move || {
            let hits = Arc::clone(&hits);
            let first = doc1.clone();
            let second = doc2.clone();
            async move {
                if hits.fetch_add(1, Ordering::SeqCst) == 0 {
                    first
                } else {
                    second
                }
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind jwks");
    let origin = format!("http://{}", listener.local_addr().expect("addr"));
    let handle = tokio::spawn(async move { axum::serve(listener, app).await });
    (origin, handle)
}

pub(super) fn sign_zoho_jwt(
    signer: &Rs256Signer,
    kid: &str,
    org_id: &str,
    webhook_id: &str,
    exp_offset_ms: i64,
) -> String {
    let now_ms = harness::frozen_unix_seconds() * 1_000;
    let header = URL_SAFE_NO_PAD.encode(format!(r#"{{"alg":"RS256","typ":"JWT","kid":"{kid}"}}"#));
    let payload = URL_SAFE_NO_PAD.encode(
        json!({
            "iss": format!("orgId:{org_id}"),
            "aud": format!("webhookId:{webhook_id}"),
            "iat": now_ms - 1_000,
            "exp": now_ms + exp_offset_ms,
        })
        .to_string(),
    );
    let signing_input = format!("{header}.{payload}");
    let sig = signer.sign(signing_input.as_bytes());
    format!("{signing_input}.{}", URL_SAFE_NO_PAD.encode(sig))
}

pub(super) async fn post_zoho_jwt(
    router: &axum::Router,
    org_id: &str,
    jwt: &str,
    body: &str,
) -> axum::response::Response {
    let path = format!("/v1/connectors/zoho/events?account_id={org_id}");
    send_with_headers(
        router,
        Method::POST,
        &path,
        None,
        body,
        &[(HeaderName::from_static("x-zdesk-jwt"), jwt)],
    )
    .await
}

fn sign_jira_bearer(client_secret: &[u8], exp_offset_secs: i64) -> String {
    let now = harness::frozen_unix_seconds();
    let key = EncodingKey::from_secret(client_secret).expect("non-empty secret");
    let tok = encode(
        &Header::new(Algorithm::HS256),
        &json!({ "iss": "jira", "exp": now + exp_offset_secs }),
        &key,
    )
    .expect("jira hs256 jwt");
    format!("Bearer {tok}")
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

async fn post_jira_bearer(
    router: &axum::Router,
    path: &str,
    auth: &str,
    body: &str,
) -> axum::response::Response {
    send_with_headers(
        router,
        Method::POST,
        path,
        None,
        body,
        &[(HeaderName::from_static("authorization"), auth)],
    )
    .await
}

async fn assert_get_validation_probes(router: &axum::Router, zoho_org: &str) {
    let zoho_probe = send_with_headers(
        router,
        Method::GET,
        &format!("/v1/connectors/zoho/events?account_id={zoho_org}"),
        None,
        "",
        &[],
    )
    .await;
    assert_eq!(zoho_probe.status(), StatusCode::OK);
    for denied in ["slack", "jira", "linear"] {
        let res = send_with_headers(
            router,
            Method::GET,
            &format!("/v1/connectors/{denied}/events"),
            None,
            "",
            &[],
        )
        .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
}

async fn assert_jira_inbound_auth(
    router: &axum::Router,
    jira_cloud: &str,
    client_secret: &[u8],
    manual_secret: &[u8],
) {
    let jira_body = json!({
        "webhookEvent": "jira:issue_created",
        "issue": { "key": "OPS-99", "fields": { "summary": "DB failover" } }
    })
    .to_string();
    let jira_path = format!("/v1/connectors/jira/events?account_id={jira_cloud}");
    for bad_auth in [
        sign_jira_bearer(b"wrong-secret", 60),
        sign_jira_bearer(client_secret, -60),
        "Basic Zm9vOmJhcg==".to_owned(),
    ] {
        let res = post_jira_bearer(router, &jira_path, &bad_auth, &jira_body).await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
    let ok_jwt = post_jira_bearer(
        router,
        &jira_path,
        &sign_jira_bearer(client_secret, 60),
        &jira_body,
    )
    .await;
    assert_eq!(ok_jwt.status(), StatusCode::OK);

    // Manual Jira Admin UI HMAC fallback verifies when Authorization header is absent.
    let forged_hmac = post_jira_signed(router, &jira_path, b"wrong", &jira_body).await;
    assert_eq!(forged_hmac.status(), StatusCode::UNAUTHORIZED);
    let unknown_hmac = post_jira_signed(
        router,
        "/v1/connectors/jira/events?account_id=unmapped",
        b"wrong",
        &jira_body,
    )
    .await;
    assert_eq!(unknown_hmac.status(), StatusCode::UNAUTHORIZED);
    let jira_body_2 = json!({
        "webhookEvent": "jira:issue_created",
        "issue": { "key": "OPS-100", "fields": { "summary": "Manual HMAC fallback" } }
    })
    .to_string();
    let ok_hmac = post_jira_signed(router, &jira_path, manual_secret, &jira_body_2).await;
    assert_eq!(ok_hmac.status(), StatusCode::OK);
}

async fn assert_zoho_inbound_jwks(
    fixture: &SymmetricFixture,
    router: &axum::Router,
    zoho_org: &str,
    zoho_hook: &str,
    signer1: &Rs256Signer,
    signer2: &Rs256Signer,
) {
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
    let no_hdr = send_with_headers(
        router,
        Method::POST,
        &format!("/v1/connectors/zoho/events?account_id={zoho_org}"),
        None,
        &zoho_body,
        &[],
    )
    .await;
    assert_eq!(no_hdr.status(), StatusCode::UNAUTHORIZED);
    for bad_jwt in [
        "not-a-jwt".to_owned(),
        sign_jira_bearer(b"hs256-not-rs256", 60)
            .trim_start_matches("Bearer ")
            .to_owned(),
        sign_zoho_jwt(signer1, "", zoho_org, zoho_hook, 60_000),
        sign_zoho_jwt(signer1, "zoho-k1", "other-org", zoho_hook, 60_000),
        sign_zoho_jwt(signer1, "zoho-k1", zoho_org, "wrong-hook", 60_000),
        sign_zoho_jwt(signer1, "zoho-k1", zoho_org, zoho_hook, -60_000),
    ] {
        let res = post_zoho_jwt(router, zoho_org, &bad_jwt, &zoho_body).await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
    let no_account_zoho = send_with_headers(
        router,
        Method::POST,
        "/v1/connectors/zoho/events",
        None,
        &zoho_body,
        &[(
            HeaderName::from_static("x-zdesk-jwt"),
            &sign_zoho_jwt(signer1, "zoho-k1", zoho_org, zoho_hook, 60_000),
        )],
    )
    .await;
    assert_eq!(no_account_zoho.status(), StatusCode::UNAUTHORIZED);
    let unmapped = post_zoho_jwt(
        router,
        "unmapped-org",
        &sign_zoho_jwt(signer1, "zoho-k1", "unmapped-org", zoho_hook, 60_000),
        &zoho_body,
    )
    .await;
    assert_eq!(unmapped.status(), StatusCode::UNAUTHORIZED);

    // Valid k1 + rotated k2 (forces live JWKS cache reload) both succeed.
    let ok_k1 = post_zoho_jwt(
        router,
        zoho_org,
        &sign_zoho_jwt(signer1, "zoho-k1", zoho_org, zoho_hook, 60_000),
        &zoho_body,
    )
    .await;
    assert_eq!(ok_k1.status(), StatusCode::OK);
    let zoho_body_rot = json!([{
        "orgId": zoho_org,
        "eventType": "Ticket_Add",
        "payload": { "id": "tk-503", "subject": "Rotated key ticket" }
    }])
    .to_string();
    let ok_k2 = post_zoho_jwt(
        router,
        zoho_org,
        &sign_zoho_jwt(signer2, "zoho-k2", zoho_org, zoho_hook, 60_000),
        &zoho_body_rot,
    )
    .await;
    assert_eq!(ok_k2.status(), StatusCode::OK);

    // Unknown kid after refresh fails closed 401; unreachable JWKS returns 503.
    let unknown_kid = post_zoho_jwt(
        router,
        zoho_org,
        &sign_zoho_jwt(signer2, "zoho-missing", zoho_org, zoho_hook, 60_000),
        &zoho_body_rot,
    )
    .await;
    assert_eq!(unknown_kid.status(), StatusCode::UNAUTHORIZED);
    let dead_router = fixture.router_with_connector_endpoint("http://127.0.0.1:1".to_owned());
    let unavailable = post_zoho_jwt(
        &dead_router,
        zoho_org,
        &sign_zoho_jwt(signer1, "zoho-k1", zoho_org, zoho_hook, 60_000),
        &zoho_body_rot,
    )
    .await;
    assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);
}

/// Dimension 1.2: Jira OAuth 2.0 `Bearer HS256 JWT` (plus manual workspace HMAC
/// fallback) and Zoho Desk `X-ZDesk-JWT` RS256 JWKS (plus `GET` URL validation
/// probe and key rotation) wake subscribed fleets with `reply_provider` and
/// `reply_address` populated; forged/expired tokens fail closed.
#[tokio::test]
async fn integration_jira_and_zoho_inbound_events() {
    let fixture = SymmetricFixture::create().await;
    fixture.seed().await;

    let jira_client_secret = b"jira-platform-oauth-client-secret";
    fixture
        .seal(
            &fixture.admin,
            &Provider::Jira.app_key(),
            &json!({
                "client_id": "jira-cid",
                "client_secret": "jira-platform-oauth-client-secret"
            })
            .to_string(),
        )
        .await;
    let jira_manual_secret = b"jira-manual-admin-secret";
    fixture
        .seal(
            &fixture.workspace,
            "jira-webhook-secret",
            r#"{"secret":"jira-manual-admin-secret"}"#,
        )
        .await;
    let jira_cloud = format!("cloud-jira-{}", mint_id());
    fixture
        .seed_install_and_trigger(Provider::Jira, &jira_cloud, &["issue_created"])
        .await;

    let signer1 = Rs256Signer::generate();
    let signer2 = Rs256Signer::generate();
    let (jwks_origin, jwks_server) =
        start_zoho_jwks_fixture(&signer1, "zoho-k1", Some((&signer2, "zoho-k2"))).await;
    let zoho_org = format!("zoho-org-{}", mint_id());
    let zoho_hook = "zoho-hook-42";
    fixture
        .seed_install_with_metadata(
            Provider::Zoho,
            &zoho_org,
            &["Ticket_Add"],
            json!({ "webhook_id": zoho_hook, "api_domain": "https://desk.zoho.in" }),
        )
        .await;

    let router = fixture.router_with_connector_endpoint(jwks_origin);
    assert_get_validation_probes(&router, &zoho_org).await;
    assert_jira_inbound_auth(&router, &jira_cloud, jira_client_secret, jira_manual_secret).await;
    assert_zoho_inbound_jwks(&fixture, &router, &zoho_org, zoho_hook, &signer1, &signer2).await;

    let rows = fixture.turns_reply_rows().await;
    assert_eq!(rows.len(), 5);
    let expected = [
        ("jira", "OPS-99"),
        ("jira", "OPS-100"),
        ("zoho", "tk-501"),
        ("zoho", "tk-502"),
        ("zoho", "tk-503"),
    ];
    for ((provider, needle), row) in expected.into_iter().zip(rows.iter()) {
        assert_eq!(row.0.as_deref(), Some(provider));
        assert!(row.1.as_deref().is_some_and(|a| a.contains(needle)));
    }

    jwks_server.abort();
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
