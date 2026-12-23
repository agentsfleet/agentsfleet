//! A secret's `restricted_fleets` list reflects the active fleets blocked from
//! inheriting that workspace secret via `fleet.access_restrictions`.
#![expect(clippy::expect_used, reason = "test preconditions fail loudly")]

use af_wire::durable_task::DurableTaskState;
use afd_api_wire::access::namespace;
use afd_auth::scope::{Scope, ScopeSet};
use afd_db::test_util::{AccessRestrictionSeed, FleetSeed, TestDatabase, mint_id};
use afd_state::FleetStatus;
use axum::Router;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::fixture::DurableTasks;
use crate::harness::{Fleet, json_body, send};

/// Unrestricted workspace secret: every active fleet inherits it.
const ALPHA: &str = "alpha-key";
/// Restricted on this workspace's fleet.
const BETA: &str = "beta-key";
/// Unrestricted workspace secret.
const GAMMA: &str = "gamma-key";
/// A provider key: reaches a run through the fleet's model, not per-fleet
/// secret inheritance.
const DELTA: &str = "delta-key";

async fn run(
    fixture: &DurableTasks<'_>,
    statement: &'static str,
    binds: (&af_core::id::Uuid7, Option<&str>),
) {
    let mut connection = fixture
        .base
        .database
        .acquire()
        .await
        .expect("fixture connection");
    let mut query = sqlx::query(statement).bind(binds.0);
    if let Some(value) = binds.1 {
        query = query.bind(value);
    }
    query
        .execute(&mut *connection)
        .await
        .expect("fixture statement");
}

/// Restricts `name` on `fleet`.
async fn restrict(fixture: &DurableTasks<'_>, fleet: &af_core::id::Uuid7, name: &str) {
    let mut connection = fixture
        .base
        .database
        .acquire()
        .await
        .expect("restriction connection");
    AccessRestrictionSeed::new(fleet, namespace::VAULT, name)
        .at(afd_db::test_util::SEEDED_AT)
        .insert(&mut *connection)
        .await
        .expect("the restriction seeds");
}

/// A fleet in another workspace of the same account restricted from `ALPHA`.
async fn foreign_fleet(fixture: &DurableTasks<'_>) {
    let workspace = fixture.base.other_workspace().await;
    let fleet = mint_id();
    let mut connection = fixture
        .base
        .database
        .acquire()
        .await
        .expect("foreign connection");
    FleetSeed::new(
        &fleet,
        &workspace,
        fixture.base.tenant(),
        FleetStatus::Active.as_str(),
    )
    .name("Foreign reader")
    .insert(&mut *connection)
    .await
    .expect("foreign fleet seeds");
    drop(connection);
    restrict(fixture, &fleet, ALPHA).await;
}

fn router(fixture: &DurableTasks<'_>, scopes: &[Scope]) -> Router {
    Fleet::live(
        fixture.base.database.clone(),
        &fixture.base.subject,
        ScopeSet::from_scopes(scopes),
    )
    .with_live_api_key(&fixture.base.token, &fixture.base.subject)
    .with_owned_workspace(fixture.base.workspace.clone())
    .router()
}

/// Secret name → the fleet names its `restricted_fleets` lists, or `None` when absent.
async fn restricted_projection(
    router: &Router,
    fixture: &DurableTasks<'_>,
) -> Vec<(String, Option<Vec<String>>)> {
    let path = format!("/v1/workspaces/{}/secrets", fixture.base.workspace);
    let response = send(router, Method::GET, &path, Some(&fixture.base.token), "").await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    body.get("secrets")
        .and_then(Value::as_array)
        .expect("secret list")
        .iter()
        .map(|secret| {
            let fleets = secret.get("restricted_fleets").map(|fleets| {
                fleets
                    .as_array()
                    .expect("fleet list")
                    .iter()
                    .map(|fleet| {
                        assert_eq!(fleet.get("id"), Some(&json!(fixture.base.fleet.as_str())));
                        fleet
                            .get("name")
                            .and_then(Value::as_str)
                            .expect("fleet name")
                            .to_owned()
                    })
                    .collect()
            });
            (
                secret
                    .get("name")
                    .and_then(Value::as_str)
                    .expect("name")
                    .to_owned(),
                fleets,
            )
        })
        .collect()
}

#[tokio::test]
async fn secret_access_projection_matches_execution_policy() {
    let lane = TestDatabase::shared();
    let fixture = DurableTasks::create(&lane).await;
    // BETA is restricted on this workspace's fleet; ALPHA is restricted only
    // in another workspace, so this workspace's list never reports it.
    let fleet = fixture.base.fleet.clone();
    restrict(&fixture, &fleet, BETA).await;
    foreign_fleet(&fixture).await;
    let owner = router(
        &fixture,
        &[Scope::SecretRead, Scope::SecretWrite, Scope::FleetRead],
    );
    let alpha_secret = json!({"host": "alpha.example.test", "token": "fixture-value"});
    let beta_secret = json!({"host": "beta.example.test", "token": "fixture-value"});
    let gamma_secret = json!({"host": "gamma.example.test", "token": "fixture-value"});
    let provider_key = json!({"provider": "anthropic", "api_key": "fixture-value"});
    for (name, kind, data) in [
        (ALPHA, "custom_secret", &alpha_secret),
        (BETA, "custom_secret", &beta_secret),
        (GAMMA, "custom_secret", &gamma_secret),
        (DELTA, "provider_key", &provider_key),
    ] {
        let path = format!("/v1/workspaces/{}/secrets", fixture.base.workspace);
        let body = json!({"name": name, "kind": kind, "data": data}).to_string();
        let stored = send(
            &owner,
            Method::POST,
            &path,
            Some(&fixture.base.token),
            &body,
        )
        .await;
        assert_eq!(stored.status(), StatusCode::CREATED, "{name} stores");
    }
    let fleet = || Some(vec!["Repair progress".to_owned()]);
    assert_eq!(
        restricted_projection(&owner, &fixture).await,
        [
            (ALPHA.into(), Some(vec![])),
            (BETA.into(), fleet()),
            (DELTA.into(), None),
            (GAMMA.into(), Some(vec![]))
        ],
        "only restricted active fleets in this workspace appear in restricted_fleets, \
         and a provider key omits the field"
    );
    let secrets_only = router(&fixture, &[Scope::SecretRead]);
    assert!(
        restricted_projection(&secrets_only, &fixture)
            .await
            .iter()
            .all(|(_, fleets)| fleets.is_none()),
        "a caller who may not read fleets learns no fleet names"
    );
    run(
        &fixture,
        include_str!("fixtures/finish_durable_tasks.sql"),
        (&fixture.base.fleet, Some(DurableTaskState::Done.as_str())),
    )
    .await;
    assert_eq!(
        restricted_projection(&owner, &fixture).await,
        [
            (ALPHA.into(), Some(vec![])),
            (BETA.into(), fleet()),
            (DELTA.into(), None),
            (GAMMA.into(), Some(vec![]))
        ],
        "finishing the tasks changes nothing; the restriction still lists"
    );
    run(
        &fixture,
        include_str!("fixtures/archive_fleet.sql"),
        (&fixture.base.fleet, Some(FleetStatus::Archived.as_str())),
    )
    .await;
    assert!(
        restricted_projection(&owner, &fixture)
            .await
            .iter()
            .filter(|(name, _)| name != DELTA)
            .all(|(_, fleets)| fleets.as_deref() == Some(&[])),
        "an archived fleet takes no work, so it is omitted from restricted_fleets"
    );
    fixture.base.cleanup().await;
}
