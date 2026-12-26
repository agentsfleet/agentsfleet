//! Operator requests authenticate through the daemon's real credential directory.

use super::TestResult;
use crate::e2e::Scenario;
use af_crypto::entropy::Entropy;
use afd_auth::{credential::CredentialKind, minted::Minted};
use afd_db::test_util::{UserSeed, mint_id};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};

pub(super) struct Operator {
    pub(super) provider: String,
    http: reqwest::Client,
    token: Minted,
    user: af_core::id::Uuid7,
    stop: CancellationToken,
    owner: AbortOnDropHandle<std::io::Result<()>>,
}

impl Operator {
    pub(super) async fn start() -> TestResult<Self> {
        let app = axum::Router::new()
            .route(
                "/users/{subject}",
                axum::routing::get(async || {
                    axum::Json(
                        json!({"public_metadata":{"scopes":"runner:write runner:tenant fleet:admin"}}),
                    )
                }),
            )
            .route(
                "/api_keys/verify",
                axum::routing::post(async |body| {
                    crate::e2e_seed_keys::verify_clerk_api_key(body)
                }),
            )
            .route(
                "/api_keys/{id}",
                axum::routing::get(async |id| crate::e2e_seed_keys::get_clerk_api_key(id)),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let provider = format!("http://{}", listener.local_addr()?);
        let stop = CancellationToken::new();
        let stopped = stop.clone();
        let owner = AbortOnDropHandle::new(tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(stopped.cancelled_owned())
                .await
        }));
        let token = Minted::draw(CredentialKind::TenantApiKey, &Entropy::new())?;
        let user = mint_id();
        crate::e2e_seed_keys::register_clerk_api_key(token.expose(), user.as_str());
        Ok(Self {
            provider,
            http: afd_identity::direct(Duration::from_secs(5)).build()?,
            token,
            user,
            stop,
            owner,
        })
    }

    pub(super) async fn seed(&self, scene: &Scenario) -> TestResult {
        let mut connection = scene.booted.database.acquire().await?;
        UserSeed::new(
            &self.user,
            &scene.tenant,
            self.user.as_str(),
            &format!("{}@fixture.test", self.user),
        )
        .insert(&mut *connection)
        .await?;
        Ok(())
    }

    pub(super) fn access<'a>(&'a self, scene: &'a Scenario) -> afd_fleet_lifecycle::Access<'a> {
        afd_fleet_lifecycle::Access {
            workspace: &scene.workspace,
            subject: self.user.as_str(),
            verified: None,
        }
    }

    /// An action on one of the caller's tenant's runners, through the tenant route.
    pub(super) async fn tenant_runner(
        &self,
        scene: &Scenario,
        runner: &af_core::id::Uuid7,
        action: &str,
    ) -> TestResult<Value> {
        let response = self
            .http
            .patch(format!("{}/v1/tenants/me/runners/{runner}", scene.base))
            .bearer_auth(self.token.expose())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(serde_json::to_vec(&json!({"action":action}))?)
            .send()
            .await?;
        Self::answer(response).await
    }

    pub(super) async fn runner(&self, scene: &Scenario, action: &str) -> TestResult<Value> {
        let path = format!("/v1/admin/runners/{}", scene.runner_id);
        let response = self
            .http
            .patch(format!("{}{path}", scene.base))
            .bearer_auth(self.token.expose())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(serde_json::to_vec(&json!({"action":action}))?)
            .send()
            .await?;
        Self::answer(response).await
    }

    pub(super) async fn archive(&self, scene: &Scenario) -> TestResult {
        let url = format!(
            "{}/v1/workspaces/{}/fleets/{}",
            scene.base, scene.workspace, scene.fleet
        );
        let current = self
            .http
            .get(&url)
            .bearer_auth(self.token.expose())
            .send()
            .await?;
        assert_eq!(current.status(), reqwest::StatusCode::OK);
        let etag = current
            .headers()
            .get(reqwest::header::ETAG)
            .ok_or("fleet ETag missing")?
            .clone();
        let response = self
            .http
            .patch(url)
            .bearer_auth(self.token.expose())
            .header(reqwest::header::IF_MATCH, etag)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(serde_json::to_vec(&json!({"status":"archived"}))?)
            .send()
            .await?;
        assert_eq!(
            crate::wire::pointer(&Self::answer(response).await?, "/status"),
            "archived"
        );
        Ok(())
    }

    /// Stop on `turn` of the scenario's fleet, addressed under `workspace`,
    /// answering the status and body as they came back.
    pub(super) async fn stop_turn(
        &self,
        scene: &Scenario,
        workspace: &af_core::id::Uuid7,
        turn: &af_core::id::Uuid7,
    ) -> TestResult<(reqwest::StatusCode, Value)> {
        stop_turn(&self.http, self.token.expose(), scene, workspace, turn).await
    }

    /// `PATCH` of `turn` on the scenario's fleet carrying `body` as it is,
    /// answering the status and body as they came back.
    pub(super) async fn patch_turn(
        &self,
        scene: &Scenario,
        turn: &af_core::id::Uuid7,
        body: &Value,
    ) -> TestResult<(reqwest::StatusCode, Value)> {
        patch_turn(
            &self.http,
            self.token.expose(),
            scene,
            &scene.workspace,
            turn,
            body,
        )
        .await
    }

    /// A `GET` of `path` on the scenario's daemon, answering the status and
    /// body as they came back.
    pub(super) async fn get(
        &self,
        scene: &Scenario,
        path: &str,
    ) -> TestResult<(reqwest::StatusCode, Value)> {
        let response = self
            .http
            .get(format!("{}{path}", scene.base))
            .bearer_auth(self.token.expose())
            .send()
            .await?;
        let status = response.status();
        let body: Value = serde_json::from_slice(&response.bytes().await?)?;
        Ok((status, body))
    }

    /// `POST W/fleets` with `message` as the first message, answering the
    /// created body after proving 201 and a `Location` naming the new fleet.
    pub(super) async fn create_fleet(&self, scene: &Scenario, message: &str) -> TestResult<Value> {
        let operation = mint_id();
        let response = self
            .http
            .post(format!(
                "{}/v1/workspaces/{}/fleets",
                scene.base, scene.workspace
            ))
            .bearer_auth(self.token.expose())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(serde_json::to_vec(
                &json!({"message": message, "operation_id": operation.as_str()}),
            )?)
            .send()
            .await?;
        let status = response.status();
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let body: Value = serde_json::from_slice(&response.bytes().await?)?;
        assert_eq!(status, reqwest::StatusCode::CREATED, "create: {body}");
        let fleet = crate::wire::pointer(&body, "/fleet/id")
            .as_str()
            .ok_or("the created fleet's id")?;
        assert!(
            location.as_deref().is_some_and(|at| at.ends_with(fleet)),
            "{location:?} names {fleet}"
        );
        Ok(body)
    }

    /// `fleet`'s live stream on the scenario's daemon, held open for `window`.
    pub(super) async fn stream(
        &self,
        scene: &Scenario,
        fleet: &af_core::id::Uuid7,
        window: Duration,
    ) -> TestResult<reqwest::Response> {
        let path = format!(
            "{}/v1/workspaces/{}/fleets/{fleet}/turns/stream",
            scene.base, scene.workspace
        );
        let response = afd_identity::direct(window)
            .build()?
            .get(path)
            .bearer_auth(self.token.expose())
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .send()
            .await?;
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        Ok(response)
    }

    async fn answer(response: reqwest::Response) -> TestResult<Value> {
        let status = response.status();
        let body: Value = serde_json::from_slice(&response.bytes().await?)?;
        assert_eq!(status, reqwest::StatusCode::OK, "operator response: {body}");
        Ok(body)
    }

    pub(super) async fn finish(mut self, scene: &Scenario) -> TestResult {
        let mut connection = scene.booted.database.acquire().await?;
        sqlx::query("DELETE FROM identity.users WHERE id=$1")
            .bind(&self.user)
            .execute(&mut *connection)
            .await?;
        self.stop.cancel();
        tokio::time::timeout(Duration::from_secs(5), &mut self.owner).await???;
        Ok(())
    }
}

/// `PATCH …/fleets/{fleet_id}/turns/{turn_id}` with `{"status":"cancelled"}`,
/// under `token`, answering the status and body as they came back.
pub(super) async fn stop_turn(
    http: &reqwest::Client,
    token: &str,
    scene: &Scenario,
    workspace: &af_core::id::Uuid7,
    turn: &af_core::id::Uuid7,
) -> TestResult<(reqwest::StatusCode, Value)> {
    let body = json!({"status":"cancelled"});
    patch_turn(http, token, scene, workspace, turn, &body).await
}

/// `PATCH …/fleets/{fleet_id}/turns/{turn_id}` carrying `body`, under `token`.
async fn patch_turn(
    http: &reqwest::Client,
    token: &str,
    scene: &Scenario,
    workspace: &af_core::id::Uuid7,
    turn: &af_core::id::Uuid7,
    body: &Value,
) -> TestResult<(reqwest::StatusCode, Value)> {
    let response = http
        .patch(format!(
            "{}/v1/workspaces/{workspace}/fleets/{}/turns/{turn}",
            scene.base, scene.fleet
        ))
        .bearer_auth(token)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(serde_json::to_vec(body)?)
        .send()
        .await?;
    let status = response.status();
    let body: Value = serde_json::from_slice(&response.bytes().await?)?;
    Ok((status, body))
}
