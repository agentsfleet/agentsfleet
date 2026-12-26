//! Provider-owned API-key metadata: owner-scoped, secret-free, cursor-paged.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use af_core::error_code;
use af_core::id::Uuid7;
use af_core::test_util::trace::Capture;
use afd_auth::scope::{Scope, ScopeSet};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{TenantSeed, TestDatabase, UserSeed, mint_id};
use axum::Router;
use http::{Method, StatusCode};
use serde_json::Value;

use crate::harness::{Fleet, InMemoryApiKeys, error_code as error_code_of, items, text};

const OWNER: &str = "user_live_api_key_metadata_owner";
const STRANGER: &str = "user_live_api_key_metadata_stranger";

#[tokio::test]
async fn api_key_metadata_is_safe_and_owner_scoped() {
    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let shared_keys = InMemoryApiKeys::new();
    let owner = Account::seed(&database, &shared_keys, OWNER, "Support triage").await;
    let stranger = Account::seed(&database, &shared_keys, STRANGER, "PR review").await;
    let capture = Capture::install();
    let owners = owner.router(&database, shared_keys.clone());
    let strangers = stranger.router(&database, shared_keys);
    let mut seen = Transcript::default();

    let live = seen.mint(&owners, &owner.token, "triage").await;
    let retired = seen.mint(&owners, &owner.token, "retired").await;
    the_owner_revokes_and_collides(&mut seen, &owners, &owner.token, &retired).await;
    the_stranger_cannot_see_or_touch(&mut seen, &strangers, &stranger, [&live, &retired]).await;
    the_owner_keeps_its_keys(&mut seen, &owners, &live, &retired).await;

    let paging_keys = [
        seen.mint(&owners, &owner.token, "page-one").await,
        seen.mint(&owners, &owner.token, "page-two").await,
    ];
    bounded_cursor_paging(&mut seen, &owners, &owner.token).await;

    let secrets = vec![
        live.key.clone(),
        retired.key.clone(),
        paging_keys[0].key.clone(),
        paging_keys[1].key.clone(),
    ];
    let (status, _) = seen
        .exchange(
            &owners,
            Method::DELETE,
            &key_path(&retired.id),
            &owner.token,
            "",
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    seen.assert_carries_none(&live, &secrets);
    assert_logs_carry_none(&capture, &live, &secrets);

    drop(capture);
    owner.cleanup(&database).await;
    stranger.cleanup(&database).await;
    drop(database);
    lane.cleanup().await;
}

async fn the_owner_revokes_and_collides(
    seen: &mut Transcript,
    owners: &Router,
    token: &str,
    retired: &Minted,
) {
    let (status, revoked) = seen
        .exchange(
            owners,
            Method::PATCH,
            &key_path(&retired.id),
            token,
            r#"{"active":false}"#,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(revoked.get("active").and_then(Value::as_bool), Some(false));

    let (status, duplicate) = seen
        .exchange(
            owners,
            Method::POST,
            "/v1/api-keys",
            token,
            r#"{"key_name":"triage"}"#,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{duplicate}");
    assert_eq!(
        error_code_of(&duplicate),
        Some(error_code::APIKEY_NAME_TAKEN.as_str())
    );
}

async fn the_stranger_cannot_see_or_touch(
    seen: &mut Transcript,
    strangers: &Router,
    stranger: &Account,
    owned: [&Minted; 2],
) {
    let (status, listed) = seen
        .exchange(strangers, Method::GET, "/v1/api-keys", &stranger.token, "")
        .await;
    assert_eq!(status, StatusCode::OK);
    let ids: Vec<&str> = items(&listed)
        .iter()
        .filter_map(|row| text(row, "id"))
        .collect();
    assert_eq!(ids, [stranger.key_id.as_str()]);
    assert_eq!(listed.get("total").and_then(Value::as_i64), Some(1));

    let [live, retired] = owned;
    for (method, key, body) in [
        (Method::PATCH, &live.id, r#"{"active":false}"#),
        (Method::DELETE, &live.id, ""),
        (Method::DELETE, &retired.id, ""),
    ] {
        let foreign = seen
            .exchange(
                strangers,
                method.clone(),
                &key_path(key),
                &stranger.token,
                body,
            )
            .await;
        let unminted = seen
            .exchange(
                strangers,
                method.clone(),
                &key_path("ak_never_minted"),
                &stranger.token,
                body,
            )
            .await;
        assert_eq!(
            (unminted.0, error_code_of(&unminted.1)),
            (
                StatusCode::NOT_FOUND,
                Some(error_code::APIKEY_NOT_FOUND.as_str())
            ),
        );
        assert_eq!(refusal(&foreign), refusal(&unminted));
    }
}

async fn the_owner_keeps_its_keys(
    seen: &mut Transcript,
    owners: &Router,
    live: &Minted,
    retired: &Minted,
) {
    let (status, listed) = seen
        .exchange(owners, Method::GET, "/v1/api-keys", &live.key, "")
        .await;
    assert_eq!(status, StatusCode::OK);
    let active = |id: &str| {
        items(&listed)
            .iter()
            .find(|row| text(row, "id") == Some(id))
            .and_then(|row| row.get("active"))
            .and_then(Value::as_bool)
    };
    assert_eq!(active(&live.id), Some(true));
    assert_eq!(active(&retired.id), Some(false));
}

async fn bounded_cursor_paging(seen: &mut Transcript, owners: &Router, token: &str) {
    let all = 5_usize;
    let (status, first) = seen
        .exchange(owners, Method::GET, "/v1/api-keys?limit=2", token, "")
        .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(items(&first).len(), 2);
    assert_eq!(first.get("total").and_then(Value::as_u64), Some(5));
    let cursor = text(&first, "next_cursor").expect("a full page continues");

    let (status, second) = seen
        .exchange(
            owners,
            Method::GET,
            &format!("/v1/api-keys?limit=2&starting_after={cursor}"),
            token,
            "",
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(items(&second).len(), 2);
    assert_eq!(second.get("total").and_then(Value::as_u64), Some(5));
    assert!(
        items(&second)
            .iter()
            .all(|row| !items(&first).contains(row))
    );

    let (status, whole) = seen
        .exchange(owners, Method::GET, "/v1/api-keys?limit=100", token, "")
        .await;
    assert_eq!(status, StatusCode::OK, "{whole}");
    assert_eq!(items(&whole).len(), all);
    assert!(whole.get("next_cursor").is_none_or(Value::is_null));
}

fn assert_logs_carry_none(capture: &Capture, live: &Minted, secrets: &[String]) {
    let events = capture.events();
    assert!(events.iter().any(|event| {
        event.field("event") == Some("apikey_minted")
            && event.field("key_id") == Some(live.id.as_str())
    }));
    let fields: Vec<String> = events
        .iter()
        .flat_map(|event| event.fields.values())
        .chain(capture.spans().iter().flat_map(|span| span.fields.values()))
        .cloned()
        .collect();
    for secret in secrets {
        assert!(fields.iter().all(|value| !value.contains(secret.as_str())));
    }
}

fn key_path(id: &str) -> String {
    format!("/v1/api-keys/{id}")
}

fn refusal((status, body): &(StatusCode, Value)) -> (StatusCode, Option<&str>, Option<&str>) {
    (*status, error_code_of(body), text(body, "detail"))
}

struct Minted {
    id: String,
    key: String,
}

#[derive(Default)]
struct Transcript {
    bodies: Vec<String>,
}

impl Transcript {
    async fn exchange(
        &mut self,
        router: &Router,
        method: Method,
        path: &str,
        token: &str,
        body: &str,
    ) -> (StatusCode, Value) {
        let response = crate::harness::send(router, method, path, Some(token), body).await;
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response bytes");
        let raw = String::from_utf8(bytes.to_vec()).expect("UTF-8");
        let answered = if raw.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&raw).expect("JSON")
        };
        if status != StatusCode::CREATED {
            self.bodies.push(raw);
        }
        (status, answered)
    }

    async fn mint(&mut self, router: &Router, token: &str, name: &str) -> Minted {
        let body = serde_json::json!({"key_name": name});
        let (status, mut minted) = self
            .exchange(
                router,
                Method::POST,
                "/v1/api-keys",
                token,
                &body.to_string(),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{minted}");
        let key = minted
            .as_object_mut()
            .and_then(|object| object.remove("key"))
            .and_then(|key| key.as_str().map(str::to_owned))
            .expect("mint reveals key once");
        assert!(
            key.starts_with("ak_"),
            "provider API key carries ak_ prefix"
        );
        self.bodies.push(minted.to_string());
        Minted {
            id: text(&minted, "id").expect("mint id").to_owned(),
            key,
        }
    }

    fn assert_carries_none(&self, live: &Minted, secrets: &[String]) {
        assert!(
            self.bodies
                .iter()
                .any(|body| body.contains(live.id.as_str()))
        );
        for body in &self.bodies {
            for secret in secrets {
                assert!(!body.contains(secret.as_str()));
            }
        }
    }
}

struct Account {
    subject: &'static str,
    tenant: Uuid7,
    key_id: String,
    token: String,
}

impl Account {
    async fn seed(
        database: &Db,
        keys: &InMemoryApiKeys,
        subject: &'static str,
        name: &str,
    ) -> Self {
        let bits = mint_id().as_str().replace('-', "");
        let token = format!("ak_{bits}");
        let key_id = keys.register_live(&token, subject);
        let account = Self {
            subject,
            tenant: mint_id(),
            key_id,
            token,
        };
        let mut connection = database.acquire().await.expect("an API connection");
        TenantSeed::new(&account.tenant)
            .name(name)
            .insert(&mut *connection)
            .await
            .expect("the tenant seeds");
        UserSeed::new(
            &mint_id(),
            &account.tenant,
            subject,
            &format!("{subject}@example.test"),
        )
        .insert(&mut *connection)
        .await
        .expect("its owner user seeds");
        account
    }

    fn router(&self, database: &Db, keys: InMemoryApiKeys) -> Router {
        Fleet::live(
            database.clone(),
            self.subject,
            ScopeSet::from_scopes(&Scope::ALL),
        )
        .with_shared_api_keys(keys)
        .with_live_ownership()
        .router()
    }

    async fn cleanup(&self, database: &Db) {
        let mut connection = database.acquire().await.expect("an API connection");
        sqlx::query("DELETE FROM identity.tenants WHERE id = $1")
            .bind(&self.tenant)
            .execute(&mut *connection)
            .await
            .expect("the scoped tenant cleans up");
    }
}
