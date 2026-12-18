//! Sign-in shape validation, host uniqueness/replace, and revocation over the
//! booted `agentsfleetd` HTTP plane and live Postgres.

use std::sync::Arc;

use af_core::env::MapEnv;
use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use afd_credential::secrets::Registry;
use afd_db::config::DbRole;
use afd_db::test_util::{
    FleetSeed, GrantSeed, TenantSeed, TestDatabase, UserSeed, WorkspaceSeed, mint_id,
};
use afd_fleet::policy::approved::Approved;
use afd_vault::Vault;
use agentsfleetd::serve::{Booted, boot};
use agentsfleetd::supervisor::Supervisor;
use agentsfleetd::test_util::install_subscriber;
use axum::http::StatusCode;
use serde_json::{Value, json};

use super::{AUDIENCE, CLIENT_ID, GOOD_KEK, SIGN_IN_SUBJECT, direct_client, mock_clerk};

struct Harness {
    lane: TestDatabase,
    provider_task: tokio::task::JoinHandle<()>,
    supervisor: Supervisor,
    booted: Booted,
    client: reqwest::Client,
    base: String,
    token: String,
    workspace: Uuid7,
    fleet: Uuid7,
}

impl Harness {
    async fn start() -> Self {
        install_subscriber();
        let (provider_base, _clerk, provider_task) = mock_clerk::start().await;
        let lane = TestDatabase::shared();
        let owner = lane.open(DbRole::Migrator, &[]).await;
        let (tenant_id, user_id, workspace, fleet) = (mint_id(), mint_id(), mint_id(), mint_id());
        let mut conn = owner.acquire().await.expect("owner conn");
        TenantSeed::new(&tenant_id)
            .insert(&mut *conn)
            .await
            .expect("tenant");
        WorkspaceSeed::new(&workspace, &tenant_id)
            .insert(&mut *conn)
            .await
            .expect("workspace");
        let subject = format!("{SIGN_IN_SUBJECT}_{user_id}");
        UserSeed::new(
            &user_id,
            &tenant_id,
            &subject,
            &format!("sign-in-{user_id}@example.test"),
        )
        .insert(&mut *conn)
        .await
        .expect("user");
        FleetSeed::new(&fleet, &workspace, &tenant_id, "active")
            .insert(&mut *conn)
            .await
            .expect("fleet");
        drop(conn);
        owner.close().await;

        let api_url = lane.api_url();
        let nats = afd_bus::test_util::lane_url().expect("lane NATS URL");
        let clerk_api_base = format!("{provider_base}/v1");
        let pairs: Vec<_> = [
            ("DATABASE_URL_API", api_url.as_str()),
            ("NATS_URL", nats.as_str()),
            ("ENCRYPTION_MASTER_KEY", GOOD_KEK),
            ("OIDC_ISSUER", provider_base.as_str()),
            ("OIDC_AUDIENCE", AUDIENCE),
            ("OIDC_CLIENT_ID", CLIENT_ID),
            ("CLERK_API_BASE", clerk_api_base.as_str()),
            ("CLERK_SECRET_KEY", "fixture-clerk-secret"),
        ]
        .into_iter()
        .chain(agentsfleetd::test_util::runner_stream::environment())
        .collect();

        let mut supervisor = Supervisor::new();
        let booted = boot(&MapEnv::from_pairs(pairs), 0, &mut supervisor)
            .await
            .expect("daemon boots");
        let exp = af_core::clock::now().as_second() + 300;
        let token = mock_clerk::sign_jwt(&json!({
            "iss": provider_base, "aud": CLIENT_ID, "sub": subject, "exp": exp,
        }));
        let base = format!("http://{}", booted.address);
        Self {
            lane,
            provider_task,
            supervisor,
            booted,
            client: direct_client(),
            base,
            token,
            workspace,
            fleet,
        }
    }

    fn secrets_url(&self) -> String {
        format!("{}/v1/workspaces/{}/secrets", self.base, self.workspace)
    }

    async fn post_secret(&self, body: &Value) -> reqwest::Response {
        self.client
            .post(self.secrets_url())
            .bearer_auth(&self.token)
            .json(body)
            .send()
            .await
            .expect("POST secrets")
    }

    async fn put_secret(&self, name: &str, body: &Value) -> reqwest::Response {
        self.client
            .put(format!("{}/{name}", self.secrets_url()))
            .bearer_auth(&self.token)
            .json(body)
            .send()
            .await
            .expect("PUT secret")
    }

    async fn list_secrets(&self) -> Value {
        let resp = self
            .client
            .get(self.secrets_url())
            .bearer_auth(&self.token)
            .send()
            .await
            .expect("GET secrets");
        assert_eq!(resp.status(), StatusCode::OK);
        resp.json().await.expect("list json")
    }

    async fn shutdown(self) {
        assert!(self.supervisor.shutdown().await.is_clean());
        self.provider_task.abort();
        drop(self.booted);
        self.lane.cleanup().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_store_secret_refuses_unknown_shape() {
    let h = Harness::start().await;

    let bad_shape = h
        .post_secret(&json!({
            "name": "bad-shape",
            "kind": "custom_secret",
            "data": { "value": "not-a-shape" }
        }))
        .await;
    assert_eq!(bad_shape.status(), StatusCode::BAD_REQUEST);
    let body: Value = bad_shape.json().await.expect("json");
    let detail = body.get("detail").and_then(Value::as_str).unwrap_or("");
    assert!(detail.contains("{token}"), "{detail}");
    assert!(detail.contains("{username, password}"), "{detail}");
    assert!(detail.contains("{headers}"), "{detail}");

    let with_provider = h
        .post_secret(&json!({
            "name": "with-provider",
            "kind": "custom_secret",
            "data": { "token": "tok", "provider": "anthropic" }
        }))
        .await;
    assert_eq!(with_provider.status(), StatusCode::BAD_REQUEST);

    let listed = h.list_secrets().await;
    assert_eq!(
        listed
            .get("secrets")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(0),
        "refused creates must store nothing"
    );

    h.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_replace_checks_the_shape() {
    let h = Harness::start().await;

    let created = h
        .post_secret(&json!({
            "name": "grafana",
            "kind": "custom_secret",
            "data": { "token": "glsa-fixture", "host": "randy.grafana.net" }
        }))
        .await;
    assert_eq!(created.status(), StatusCode::CREATED);

    let bad_put = h
        .put_secret("grafana", &json!({ "data": { "api_key": "wrong-shape" } }))
        .await;
    assert_eq!(bad_put.status(), StatusCode::BAD_REQUEST);
    let body: Value = bad_put.json().await.expect("json");
    let detail = body.get("detail").and_then(Value::as_str).unwrap_or("");
    assert!(detail.contains("{token}"), "{detail}");
    assert!(detail.contains("{username, password}"), "{detail}");
    assert!(detail.contains("{headers}"), "{detail}");

    h.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_store_secret_refuses_unreadable_host() {
    let h = Harness::start().await;

    let bad_host = h
        .post_secret(&json!({
            "name": "bad-host",
            "kind": "custom_secret",
            "data": { "token": "tok-fixture", "host": "not a host" }
        }))
        .await;
    assert_eq!(bad_host.status(), StatusCode::BAD_REQUEST);
    let body: Value = bad_host.json().await.expect("json");
    let detail = body.get("detail").and_then(Value::as_str).unwrap_or("");
    assert!(detail.contains("host"), "{detail}");

    // One sign-in per host: second secret for the same canonical host returns 409 UZ-VAULT-007,
    // and passing `replaces` swaps them atomically.
    let first = h
        .post_secret(&json!({
            "name": "grafana-a",
            "kind": "custom_secret",
            "data": { "token": "tok-a", "host": "RANDY.GRAFANA.NET." }
        }))
        .await;
    assert_eq!(first.status(), StatusCode::CREATED);

    let conflict = h
        .post_secret(&json!({
            "name": "grafana-b",
            "kind": "custom_secret",
            "data": { "token": "tok-b", "host": "randy.grafana.net" }
        }))
        .await;
    assert_eq!(conflict.status(), StatusCode::CONFLICT);
    let conflict_body: Value = conflict.json().await.expect("conflict json");
    assert_eq!(
        conflict_body.get("error_code").and_then(Value::as_str),
        Some("UZ-VAULT-007")
    );
    assert_eq!(
        conflict_body.get("current_state").and_then(Value::as_str),
        Some("host_held")
    );

    let replaced = h
        .post_secret(&json!({
            "name": "grafana-b",
            "kind": "custom_secret",
            "data": { "token": "tok-b", "host": "randy.grafana.net" },
            "replaces": "grafana-a"
        }))
        .await;
    assert_eq!(replaced.status(), StatusCode::CREATED);

    let listed = h.list_secrets().await;
    let items = listed
        .get("secrets")
        .and_then(Value::as_array)
        .expect("secrets array");
    assert_eq!(items.len(), 1);
    let first = items.first().expect("one stored secret");
    assert_eq!(first.get("name").and_then(Value::as_str), Some("grafana-b"));
    assert_eq!(
        first.get("host").and_then(Value::as_str),
        Some("randy.grafana.net")
    );
    assert_eq!(first.get("shape").and_then(Value::as_str), Some("token"));

    h.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_revoked_secret_absent_from_next_run() {
    let h = Harness::start().await;

    let created = h
        .post_secret(&json!({
            "name": "grafana",
            "kind": "custom_secret",
            "data": { "token": "glsa-revoke-fixture", "host": "randy.grafana.net" }
        }))
        .await;
    assert_eq!(created.status(), StatusCode::CREATED);

    let kek = Arc::new(Kek::from_hex(GOOD_KEK).expect("kek"));
    let vault = Vault::new(h.booted.database.clone(), kek, Entropy::new());
    let empty_mcp = std::collections::BTreeSet::new();
    let declared_before = afd_credential::secrets::declared_with_mcp(
        &vault,
        &h.workspace,
        &["grafana"],
        &empty_mcp,
        &Registry::SHIPPED,
    )
    .await
    .expect("declared before revoke");
    assert!(declared_before.secrets_map().contains_key("grafana"));

    // Seed an approved grant and revoke it through the live HTTP route.
    let grant_id = {
        let mut conn = h.booted.database.acquire().await.expect("conn");
        GrantSeed::new(&h.fleet, "grafana", "secret", "approved")
            .insert(&mut *conn)
            .await
            .expect("seed approved grant")
    };
    let revoke_resp = h
        .client
        .delete(format!(
            "{}/v1/workspaces/{}/fleets/{}/integration-grants/{}",
            h.base, h.workspace, h.fleet, grant_id
        ))
        .bearer_auth(&h.token)
        .send()
        .await
        .expect("DELETE grant");
    assert_eq!(revoke_resp.status(), StatusCode::NO_CONTENT);

    // The next run reads approved + revoked grants; `grafana` is now revoked
    // and omitted from `with_workspace_defaults`.
    let mut conn = h.booted.database.acquire().await.expect("conn");
    let approved = Approved::read_on(&mut conn, &h.fleet)
        .await
        .expect("read approved");
    let revoked = Approved::read_revoked_on(&mut conn, &h.fleet)
        .await
        .expect("read revoked");
    assert!(revoked.contains("grafana"));
    let next_approved =
        approved.with_workspace_defaults(&revoked, &declared_before, &Registry::SHIPPED);
    assert!(
        !next_approved.holds("grafana", "secret"),
        "revoked secret must be absent from the next run's approved grants"
    );

    h.shutdown().await;
}
