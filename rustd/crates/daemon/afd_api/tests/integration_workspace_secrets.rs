//! Secret and onboarding HTTP lifecycles over live Postgres.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use crate::harness;

use af_core::id::Uuid7;
use afd_auth::scope::{Scope, ScopeSet};
use afd_connector::registry::test_apps::{app_entry, publish_app};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{TenantSeed, TestDatabase, UserSeed, WorkspaceSeed, mint_id};
use afd_vault::{Kind, SecretBody, SecretName};
use http::{Method, StatusCode};
use serde_json::Value;

use self::harness::{Fleet, json_body, send};

const SUBJECT: &str = "user_live_secrets";
const SECRET: &str = "anthropic-live";
/// The person the checkpoint-key case signs in as.
const KEY_SUBJECT: &str = "user_live_checkpoint_key";
/// The person the published-app case signs in as.
const APP_SUBJECT: &str = "user_live_app_name";
/// The person the host-required & legacy hostless custom secret case signs in as.
const HOST_SUBJECT: &str = "user_live_custom_host";

#[tokio::test]
async fn secrets_and_onboarding_round_trip_through_http() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    let router = Fleet::live(
        fixture.database.clone(),
        SUBJECT,
        ScopeSet::from_scopes(&Scope::ALL),
    )
    .with_live_api_key(&fixture.token, SUBJECT)
    .with_owned_workspace(fixture.workspace.clone())
    .router();
    let workspace = format!("/v1/workspaces/{}", fixture.workspace.as_str());

    exercise_secrets(&router, &fixture.token, &workspace).await;

    fixture.cleanup().await;
}

/// The workspace's checkpoint key as the vault stores it: its sealed payload.
async fn stored_checkpoint_key(database: &Db, workspace: &Uuid7) -> Option<Vec<u8>> {
    let mut connection = database.acquire().await.expect("an API connection");
    sqlx::query_scalar(
        "SELECT secret_ciphertext FROM vault.secrets WHERE workspace_id = $1 AND key_name = $2",
    )
    .bind(workspace)
    .bind(afd_vault::CHECKPOINT_KEY_NAME)
    .fetch_optional(&mut *connection)
    .await
    .expect("the vault answers")
}

/// One tenant write to a reserved `name`, and what it must answer.
async fn refused_as_reserved(
    router: &axum::Router,
    method: Method,
    collection: &str,
    name: &str,
    token: &str,
) {
    let item = format!("{collection}/{name}");
    let uri = if method == Method::POST {
        collection
    } else {
        &item
    };
    let body = if method == Method::POST {
        format!(r#"{{"name":"{name}","kind":"custom_secret","data":{{"token":"tenant-chosen"}}}}"#)
    } else if method == Method::PUT {
        r#"{"data":{"token":"tenant-chosen"}}"#.to_owned()
    } else {
        String::new()
    };
    let refused = send(router, method.clone(), uri, Some(token), &body).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN, "{method}");
    let problem = json_body(refused).await;
    assert_eq!(
        problem.get("error_code").and_then(Value::as_str),
        Some("UZ-VAULT-006"),
        "{method}"
    );
}

// The tenant sees the row the daemon wrote in its own vault and cannot change
// it: a create before the row exists plants nothing, and a create, replace or
// delete after it leaves the stored bytes as they were.
#[tokio::test]
async fn the_checkpoint_secret_is_listed_and_refuses_a_tenant_write() {
    let fixture = Fixture::signed_in_as(KEY_SUBJECT, "checkpoint-key-live@example.test").await;
    fixture.seed().await;
    let fleet = Fleet::live(
        fixture.database.clone(),
        KEY_SUBJECT,
        ScopeSet::from_scopes(&Scope::ALL),
    )
    .with_live_api_key(&fixture.token, KEY_SUBJECT)
    .with_owned_workspace(fixture.workspace.clone());
    let keys = afd_api_operator::OperatorPlane::checkpoint_keys(&fleet).clone();
    let router = fleet.router();
    let collection = format!("/v1/workspaces/{}/secrets", fixture.workspace.as_str());
    let refuse = async |method| {
        let name = afd_vault::CHECKPOINT_KEY_NAME;
        refused_as_reserved(&router, method, &collection, name, &fixture.token).await;
    };

    refuse(Method::POST).await;
    assert_eq!(
        stored_checkpoint_key(&fixture.database, &fixture.workspace).await,
        None,
        "a tenant cannot plant the key before the daemon writes it"
    );

    keys.save_key(&fixture.workspace)
        .await
        .expect("the daemon writes the workspace's key");
    let written = stored_checkpoint_key(&fixture.database, &fixture.workspace).await;
    assert!(written.is_some());
    let listed =
        json_body(send(&router, Method::GET, &collection, Some(&fixture.token), "").await).await;
    let names: Vec<&str> = listed
        .get("secrets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|secret| secret.get("name").and_then(Value::as_str))
        .collect();
    assert_eq!(names, [afd_vault::CHECKPOINT_KEY_NAME]);

    for method in [Method::POST, Method::PUT, Method::DELETE] {
        refuse(method).await;
    }
    assert_eq!(
        stored_checkpoint_key(&fixture.database, &fixture.workspace).await,
        written,
        "the stored bytes are unchanged"
    );

    fixture.cleanup().await;
}

// The name holds the connection a person makes later, so it is taken from the
// moment the app's row exists. A secret saved before then can still be deleted.
#[tokio::test]
async fn a_published_app_reserves_its_name_and_frees_what_was_saved_under_it() {
    let fixture = Fixture::signed_in_as(APP_SUBJECT, "app-name-live@example.test").await;
    fixture.seed().await;
    let app = publish_app(&fixture.lane, app_entry("amber-otter-mcp")).await;
    let router = Fleet::live(
        fixture.database.clone(),
        APP_SUBJECT,
        ScopeSet::from_scopes(&Scope::ALL),
    )
    .with_live_api_key(&fixture.token, APP_SUBJECT)
    .with_owned_workspace(fixture.workspace.clone())
    .router();
    let collection = format!("/v1/workspaces/{}/secrets", fixture.workspace.as_str());

    for method in [Method::POST, Method::PUT] {
        refused_as_reserved(&router, method, &collection, app.id(), &fixture.token).await;
    }

    let vault = harness::vault(fixture.database.clone());
    let name = SecretName::parse(app.id()).expect("an app's id names a secret");
    let data = serde_json::from_str(r#"{"token":"saved-earlier","host":"api.example.test"}"#)
        .expect("raw JSON");
    let saved = SecretBody::parse(data, Kind::CustomSecret).expect("a custom secret");
    let created = vault.create(&fixture.workspace, &name, &saved, af_core::clock::now());
    created.await.expect("a secret saved before the app was");
    let item = format!("{collection}/{}", app.id());
    let deleted = send(&router, Method::DELETE, &item, Some(&fixture.token), "").await;
    assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
    let left = vault.load(&fixture.workspace, &name).await;
    assert!(left.expect("the vault answers").is_none(), "it is gone");

    fixture.cleanup().await;
}

/// New and replaced `custom_secret` entries require a valid host without URL
/// credentials; pre-existing legacy hostless rows remain readable and removable.
#[tokio::test]
async fn custom_secret_requires_host_while_legacy_hostless_rows_read_and_delete_cleanly() {
    let fixture = Fixture::signed_in_as(HOST_SUBJECT, "host-secret-live@example.test").await;
    fixture.seed().await;
    let router = Fleet::live(
        fixture.database.clone(),
        HOST_SUBJECT,
        ScopeSet::from_scopes(&Scope::ALL),
    )
    .with_live_api_key(&fixture.token, HOST_SUBJECT)
    .with_owned_workspace(fixture.workspace.clone())
    .router();
    let collection = format!("/v1/workspaces/{}/secrets", fixture.workspace.as_str());

    // Hostless custom_secret and URL-with-userinfo are refused on POST.
    for body in [
        r#"{"name":"no-host","kind":"custom_secret","data":{"token":"tok_1"}}"#,
        r#"{"name":"cred-url","kind":"custom_secret","data":{"token":"tok_1","host":"https://user:pass@api.example.com"}}"#,
    ] {
        let resp = send(
            &router,
            Method::POST,
            &collection,
            Some(&fixture.token),
            body,
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(
            json_body(resp)
                .await
                .get("error_code")
                .and_then(Value::as_str),
            Some("UZ-VAULT-001")
        );
    }

    // Valid URL host is normalized to canonical hostname on POST.
    let created = send(
        &router,
        Method::POST,
        &collection,
        Some(&fixture.token),
        r#"{"name":"scoped-api","kind":"custom_secret","data":{"token":"tok_1","host":"https://API.Example.com:8443/v1"}}"#,
    )
    .await;
    assert_eq!(created.status(), StatusCode::CREATED);

    seed_legacy_hostless_secret(&fixture.database, &fixture.workspace).await;

    // Listing returns both secrets cleanly: scoped-api with canonical host, legacy row with host: null.
    let listed =
        json_body(send(&router, Method::GET, &collection, Some(&fixture.token), "").await).await;
    let items = listed
        .get("secrets")
        .and_then(Value::as_array)
        .expect("secrets array");
    let scoped = items
        .iter()
        .find(|s| s.get("name").and_then(Value::as_str) == Some("scoped-api"))
        .expect("scoped-api listed");
    assert_eq!(
        scoped.get("host").and_then(Value::as_str),
        Some("api.example.com")
    );
    let legacy = items
        .iter()
        .find(|s| s.get("name").and_then(Value::as_str) == Some("legacy-mcp-secret"))
        .expect("legacy-mcp-secret listed");
    assert!(legacy.get("host").is_none_or(Value::is_null));

    // Replacing legacy row without host fails; deleting removes it.
    let legacy_path = format!("{collection}/legacy-mcp-secret");
    let bad_put = send(
        &router,
        Method::PUT,
        &legacy_path,
        Some(&fixture.token),
        r#"{"data":{"token":"still_no_host"}}"#,
    )
    .await;
    assert_eq!(bad_put.status(), StatusCode::BAD_REQUEST);

    let deleted = send(
        &router,
        Method::DELETE,
        &legacy_path,
        Some(&fixture.token),
        "",
    )
    .await;
    assert_eq!(deleted.status(), StatusCode::NO_CONTENT);

    fixture.cleanup().await;
}

async fn seed_legacy_hostless_secret(database: &Db, workspace: &Uuid7) {
    let mut conn = database.acquire().await.expect("db conn");
    let envelope = af_crypto::envelope::Sealer::new()
        .seal(
            &af_crypto::secret::Kek::from_bytes([7; 32]),
            &af_crypto::aad::Aad::new(workspace.as_str(), "legacy-mcp-secret"),
            br#"{"token":"legacy_tok"}"#,
        )
        .expect("seal legacy");
    sqlx::query(
        "INSERT INTO vault.secrets \
           (id, workspace_id, key_name, dek_ciphertext, dek_nonce, dek_tag, \
            secret_nonce, secret_ciphertext, secret_tag, kek_version, meta_kind, meta_shape, meta_host, created_at, updated_at) \
         VALUES ($1, $2, 'legacy-mcp-secret', $3, $4, $5, $6, $7, $8, $9, 'custom_secret', 'token', NULL, now(), now())",
    )
    .bind(mint_id())
    .bind(workspace)
    .bind(envelope.wrapped_dek())
    .bind(envelope.dek_nonce().as_slice())
    .bind(envelope.dek_tag().as_slice())
    .bind(envelope.payload_nonce().as_slice())
    .bind(envelope.payload_ciphertext())
    .bind(envelope.payload_tag().as_slice())
    .bind(envelope.kek_version())
    .execute(&mut *conn)
    .await
    .expect("seed legacy hostless secret");
}

async fn exercise_secrets(router: &axum::Router, token: &str, workspace: &str) {
    let collection = format!("{workspace}/secrets");
    create_and_list_secret(router, token, &collection).await;
    replace_secret_and_check_onboarding(router, token, workspace, &collection).await;
    delete_secret_twice(router, token, &collection).await;
}

async fn create_and_list_secret(router: &axum::Router, token: &str, collection: &str) {
    let created = send(
        router,
        Method::POST,
        collection,
        Some(token),
        r#"{"name":"anthropic-live","kind":"provider_key","data":{"provider":"anthropic","api_key":"sk-live"}}"#,
    )
    .await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let duplicate = send(
        router,
        Method::POST,
        collection,
        Some(token),
        r#"{"name":"anthropic-live","kind":"provider_key","data":{"provider":"anthropic","api_key":"sk-other"}}"#,
    )
    .await;
    assert_eq!(duplicate.status(), StatusCode::CONFLICT);

    let listed = send(router, Method::GET, collection, Some(token), "").await;
    assert_eq!(listed.status(), StatusCode::OK);
    let listed = json_body(listed).await;
    let held = listed
        .get("secrets")
        .and_then(Value::as_array)
        .and_then(|items| {
            items
                .iter()
                .find(|item| item.get("name") == Some(&Value::from(SECRET)))
        })
        .expect("the stored secret is listed");
    assert_eq!(
        held.get("provider").and_then(Value::as_str),
        Some("anthropic")
    );
    assert!(
        held.get("data").is_none(),
        "plaintext is not a list projection"
    );
}

async fn replace_secret_and_check_onboarding(
    router: &axum::Router,
    token: &str,
    workspace: &str,
    collection: &str,
) {
    let replaced = send(
        router,
        Method::PUT,
        &format!("{collection}/{SECRET}"),
        Some(token),
        r#"{"data":{"provider":"anthropic","api_key":"sk-replaced"}}"#,
    )
    .await;
    assert_eq!(replaced.status(), StatusCode::OK);

    let onboarding = send(
        router,
        Method::GET,
        &format!("{workspace}/onboarding"),
        Some(token),
        "",
    )
    .await;
    assert_eq!(onboarding.status(), StatusCode::OK);
    let onboarding = json_body(onboarding).await;
    assert_eq!(
        onboarding.get("has_secret").and_then(Value::as_bool),
        Some(true)
    );
}

async fn delete_secret_twice(router: &axum::Router, token: &str, collection: &str) {
    for _attempt in 0..2 {
        let deleted = send(
            router,
            Method::DELETE,
            &format!("{collection}/{SECRET}"),
            Some(token),
            "",
        )
        .await;
        assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
    }
}

struct Fixture {
    lane: TestDatabase,
    database: Db,
    tenant: Uuid7,
    workspace: Uuid7,
    user: Uuid7,
    token: String,
    /// Who the fixture signs in as; unique per test, as the shared lane's
    /// person rows are.
    subject: &'static str,
    email: &'static str,
}

impl Fixture {
    async fn create() -> Self {
        Self::signed_in_as(SUBJECT, "secrets-live@example.test").await
    }

    async fn signed_in_as(subject: &'static str, email: &'static str) -> Self {
        let lane = TestDatabase::shared();
        let token_bits = format!("{}{}", mint_id(), mint_id()).replace('-', "");
        Self {
            database: lane.open(DbRole::Api, &[]).await,
            tenant: mint_id(),
            workspace: mint_id(),
            user: mint_id(),
            token: format!("ak_{token_bits}"),
            subject,
            email,
            lane,
        }
    }

    async fn seed(&self) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        TenantSeed::new(&self.tenant)
            .name("Secrets live")
            .insert(&mut *connection)
            .await
            .expect("the tenant seeds");
        WorkspaceSeed::new(&self.workspace, &self.tenant)
            .name("secrets")
            .insert(&mut *connection)
            .await
            .expect("its workspace seeds");
        UserSeed::new(&self.user, &self.tenant, self.subject, self.email)
            .insert(&mut *connection)
            .await
            .expect("its person seeds");
    }

    async fn cleanup(self) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        sqlx::query("DELETE FROM identity.tenants WHERE id = $1")
            .bind(&self.tenant)
            .execute(&mut *connection)
            .await
            .expect("the scoped fixture cleans up");
        drop(connection);
        drop(self.database);
        self.lane.cleanup().await;
    }
}
