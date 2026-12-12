//! Runner-token rotation through the production router and live Postgres.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use crate::harness;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_wire::runner::{AssignedPolicy, NetworkPolicy, RegisterRequest, SandboxTier};
use afd_auth::scope::{Scope, ScopeSet};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{TenantSeed, TestDatabase, UserSeed, mint_id};
use afd_runner::Runners;
use http::{Method, StatusCode};
use jiff::Timestamp;
use std::borrow::Cow;

use self::harness::{Fleet, json_body, send};

const OPERATOR_PREFIX: &str = "fixture:platform-operator-";
const NOW: Timestamp = Timestamp::constant(1_760_000_000, 0);

#[tokio::test]
async fn platform_operator_rotates_runner_token_once() {
    let fixtures = Fixtures::create().await;
    fixtures.seed_operator().await;

    let runners = Runners::new(fixtures.database.clone(), Entropy::new());
    let enrolled = runners
        .register(&enrolment(), &fixtures.operator_subject, NOW)
        .await
        .expect("the runner enrols");
    let runner_id = enrolled.runner_id.clone();
    let old_token = enrolled.token.expose().to_owned();
    let router = Fleet::live(
        fixtures.database.clone(),
        &fixtures.operator_subject,
        ScopeSet::from_scopes(&[Scope::RunnerWrite]),
    )
    .with_live_api_key(&fixtures.operator_token, &fixtures.operator_subject)
    .router();

    let before = send(&router, Method::GET, "/v1/runners/me", Some(&old_token), "").await;
    assert_eq!(before.status(), StatusCode::OK);

    let rotated = send(
        &router,
        Method::PATCH,
        &format!("/v1/admin/runners/{runner_id}"),
        Some(&fixtures.operator_token),
        r#"{"action":"rotate"}"#,
    )
    .await;
    assert_eq!(rotated.status(), StatusCode::OK);
    assert_eq!(
        rotated.headers().get(http::header::CACHE_CONTROL),
        Some(&http::HeaderValue::from_static("no-store"))
    );
    let payload = json_body(rotated).await;
    assert_eq!(
        payload.get("id").and_then(serde_json::Value::as_str),
        Some(runner_id.as_str())
    );
    let new_token = payload
        .get("runner_token")
        .and_then(serde_json::Value::as_str)
        .expect("rotation reveals one replacement token")
        .to_owned();
    assert_ne!(new_token, old_token);

    let retired = send(&router, Method::GET, "/v1/runners/me", Some(&old_token), "").await;
    assert_eq!(retired.status(), StatusCode::UNAUTHORIZED);
    let replacement = send(&router, Method::GET, "/v1/runners/me", Some(&new_token), "").await;
    assert_eq!(replacement.status(), StatusCode::OK);
    assert_eq!(
        fixtures.rotation_actor(&runner_id).await,
        fixtures.operator_subject
    );

    // A runner the platform never enrolled has no token to rotate, and the
    // refusal reveals nothing a client could hold.
    let unknown = mint_id();
    let refused = send(
        &router,
        Method::PATCH,
        &format!("/v1/admin/runners/{unknown}"),
        Some(&fixtures.operator_token),
        r#"{"action":"rotate"}"#,
    )
    .await;
    assert_eq!(refused.status(), StatusCode::NOT_FOUND);
    assert!(
        json_body(refused).await.get("runner_token").is_none(),
        "a refused rotation carries no token"
    );

    fixtures.cleanup().await;
}

fn enrolment() -> RegisterRequest<'static> {
    RegisterRequest {
        // A host of its own: the platform registers each host once.
        host_id: Cow::Owned(format!("rotate-{}.fixture.test", mint_id())),
        assigned_policy: AssignedPolicy {
            durable_tasks_enabled: af_wire::test_util::DURABLE_TASKS_DEFAULT_ENABLED,
            decision_model_id: None,
            sandbox_tier: SandboxTier::Firecracker,
            network_policy: NetworkPolicy::AllowAll,
            registry_allowlist: Vec::new(),
            worker_count: 1,
        },
        labels: vec![Cow::Borrowed("rotation")],
    }
}

struct Fixtures {
    lane: TestDatabase,
    database: Db,
    tenant: Uuid7,
    user: Uuid7,
    operator_subject: String,
    operator_token: String,
}

impl Fixtures {
    async fn create() -> Self {
        let lane = TestDatabase::shared();
        let first = mint_id().as_str().replace('-', "");
        let second = mint_id().as_str().replace('-', "");
        Self {
            database: lane.open(DbRole::Api, &[]).await,
            tenant: mint_id(),
            user: mint_id(),
            operator_subject: format!("{OPERATOR_PREFIX}{}", mint_id()),
            operator_token: format!("ak_{first}{second}"),
            lane,
        }
    }

    async fn seed_operator(&self) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        TenantSeed::new(&self.tenant)
            .name("Rotation test")
            .insert(&mut *connection)
            .await
            .expect("the operator's tenant seeds");
        UserSeed::new(
            &self.user,
            &self.tenant,
            &self.operator_subject,
            "rotation-operator@example.test",
        )
        .insert(&mut *connection)
        .await
        .expect("the operator user seeds");
    }

    async fn rotation_actor(&self, runner_id: &Uuid7) -> String {
        let mut connection = self.database.acquire().await.expect("an API connection");
        sqlx::query_scalar(
            "SELECT metadata ->> 'actor_id' FROM runner.history \
             WHERE runner_id = $1 AND event_type = 'runner_token_rotated'",
        )
        .bind(runner_id)
        .fetch_one(&mut *connection)
        .await
        .expect("the rotation event records its actor")
    }

    async fn cleanup(self) {
        drop(self.database);
        self.lane.cleanup().await;
    }
}
