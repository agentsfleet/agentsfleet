//! What a fleet inherits from its workspace can be restricted per fleet and
//! restored either through an `access_restore` approval card or directly via
//! `DELETE /access-restrictions/{id}` (which atomically resolves any open
//! restore card). Checkout repositories are plain fleet configuration.

use super::files::TINY_PNG;
use super::fixture::{Fixture, SESSION};
use super::seed::{BOUNDARY, build_multipart};
use super::{json_body, mint, send};
use crate::harness::GithubState;
use af_core::id::Uuid7;
use afd_api_tenant::services::GithubRepository;
use afd_api_wire::access::namespace;
use afd_approval::{AccessRestrictions, Requested, ResourceKind, Wanted};
use afd_auth::scope::Scope;
use axum::Router;
use http::{Method, StatusCode};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The workspace secret the fleet restricts and asks to restore.
const SENTRY: &str = "sentry";

/// Creates a fleet, restricts [`SENTRY`] through `POST /access-restrictions`,
/// and raises a restore card via [`AccessRestrictions::request_restore`].
async fn restricted_and_asked(f: &Fixture, router: &Router, bearer: &str) -> (Uuid7, Uuid7, Uuid7) {
    let created = f.create_fleet(router, bearer).await;
    let id = |pointer: &str| {
        Uuid7::parse(
            created
                .pointer(pointer)
                .and_then(Value::as_str)
                .expect(pointer),
        )
        .expect("a UUIDv7")
    };
    let (fleet, turn) = (id("/fleet/id"), id("/accepted/turn_id"));
    let restrict_path = format!("{}/access-restrictions", f.fleet(fleet.as_str()));
    let body = json!({
        "namespace": namespace::VAULT,
        "name": SENTRY,
    })
    .to_string();
    let restricted = send(router, Method::POST, &restrict_path, Some(bearer), &body).await;
    assert_eq!(restricted.status(), StatusCode::CREATED);
    let restriction = Uuid7::parse(
        json_body(restricted)
            .await
            .get("id")
            .and_then(Value::as_str)
            .expect("restriction id"),
    )
    .expect("restriction uuid");

    let requested = AccessRestrictions::new(f.db.clone(), af_crypto::entropy::Entropy::new())
        .request_restore(
            &f.workspace,
            &fleet,
            Wanted {
                name: SENTRY,
                kind: ResourceKind::Secret,
                hosts: &[],
                turn: &turn,
                call: None,
            },
            af_core::clock::now(),
        )
        .await
        .expect("the restore request raises a card");
    let Requested::Raised { gate, .. } = requested else {
        panic!("a restricted resource raises a restore card: {requested:?}");
    };
    (fleet, restriction, gate)
}

/// Whether `restriction` still exists in `fleet.access_restrictions`.
async fn restriction_exists(f: &Fixture, restriction: &Uuid7) -> bool {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM fleet.access_restrictions WHERE id = $1)")
        .bind(restriction)
        .fetch_one(&mut *f.db.acquire().await.expect("a connection"))
        .await
        .expect("the restriction reads")
}

/// The approval card's stored status.
async fn gate_status(f: &Fixture, gate: &Uuid7) -> String {
    sqlx::query_scalar("SELECT status FROM fleet.approvals WHERE id = $1")
        .bind(gate)
        .fetch_one(&mut *f.db.acquire().await.expect("a connection"))
        .await
        .expect("the gate reads")
}

/// An API key holding `approval:resolve` approves a restore card, deleting the
/// restriction row so future runs inherit the resource again.
#[tokio::test]
async fn an_api_key_holding_the_scope_approves_a_restore_card() {
    let f = Fixture::create().await;
    let key = f.router();
    let (_fleet, restriction, gate) = restricted_and_asked(&f, &key, &f.token).await;
    let approve = format!("/v1/workspaces/{}/approvals/{gate}/approve", f.workspace);

    let approved = send(&key, Method::POST, &approve, Some(&f.token), "").await;
    assert_eq!(approved.status(), StatusCode::OK);
    assert!(
        !restriction_exists(&f, &restriction).await,
        "approving the restore card removes the restriction"
    );
    assert_eq!(gate_status(&f, &gate).await, "approved");
    f.cleanup().await;
}

/// Deleting a restriction directly restores access AND atomically resolves any
/// open `access_restore` card so nothing is orphaned.
#[tokio::test]
async fn deleting_a_restriction_lifts_it_and_resolves_the_open_restore_card() {
    let f = Fixture::create().await;
    let person = f.signed_in(f.owner.as_str());
    let (fleet, restriction, gate) = restricted_and_asked(&f, &person, SESSION).await;
    let restore = format!(
        "{}/access-restrictions/{restriction}",
        f.fleet(fleet.as_str())
    );

    let lifted = send(&f.router(), Method::DELETE, &restore, Some(&f.token), "").await;
    assert_eq!(lifted.status(), StatusCode::NO_CONTENT);
    assert!(!restriction_exists(&f, &restriction).await);
    assert_eq!(
        gate_status(&f, &gate).await,
        "approved",
        "lifting the restriction resolves the pending restore card"
    );

    let after = send(
        &person,
        Method::GET,
        &format!("{}/access", f.fleet(fleet.as_str())),
        Some(SESSION),
        "",
    )
    .await;
    assert_eq!(after.status(), StatusCode::OK);
    let after = json_body(after).await;
    assert!(
        after["items"]
            .as_array()
            .expect("items array")
            .iter()
            .all(|item| item["status"] != "restricted")
    );

    // Repeating DELETE returns idempotent 204; repeat POST returns 200;
    // MCP & app restrictions report their analytics kinds; absent fleet returns 404.
    assert_restriction_edge_cases(&f, &person, &fleet, &restriction, &restore).await;
    f.cleanup().await;
}

async fn assert_restriction_edge_cases(
    f: &Fixture,
    person: &Router,
    fleet: &Uuid7,
    restriction: &Uuid7,
    restore: &str,
) {
    assert_eq!(
        send(&f.router(), Method::DELETE, restore, Some(&f.token), "")
            .await
            .status(),
        StatusCode::NO_CONTENT
    );

    let url = format!("{}/access-restrictions", f.fleet(fleet.as_str()));
    let gh = json!({"namespace": namespace::VAULT, "name": "github"}).to_string();
    for expected in [StatusCode::CREATED, StatusCode::OK] {
        assert_eq!(
            send(person, Method::POST, &url, Some(SESSION), &gh)
                .await
                .status(),
            expected
        );
    }
    let mcp = json!({"namespace": namespace::MCP, "name": "notion-mcp"}).to_string();
    let mcp_created = send(person, Method::POST, &url, Some(SESSION), &mcp).await;
    assert_eq!(mcp_created.status(), StatusCode::CREATED);
    let mcp_id = json_body(mcp_created).await["id"]
        .as_str()
        .expect("mcp id")
        .to_owned();
    assert_eq!(
        send(
            &f.router(),
            Method::DELETE,
            &format!("{url}/{mcp_id}"),
            Some(&f.token),
            ""
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let bad_req = send(person, Method::POST, &url, Some(SESSION), r#"{"name":" "}"#).await;
    assert_eq!(bad_req.status(), StatusCode::BAD_REQUEST);
    assert_eq!(json_body(bad_req).await["error_code"], "UZ-REQ-001");
    let absent = afd_db::test_util::mint_id();
    let absent_url = format!("{}/access-restrictions", f.fleet(absent.as_str()));
    let post_absent = send(person, Method::POST, &absent_url, Some(SESSION), &gh).await;
    assert_eq!(post_absent.status(), StatusCode::NOT_FOUND);
    assert_eq!(json_body(post_absent).await["error_code"], "UZ-AGT-009");
    let del_absent = send(
        &f.router(),
        Method::DELETE,
        &format!("{absent_url}/{restriction}"),
        Some(&f.token),
        "",
    )
    .await;
    assert_eq!(del_absent.status(), StatusCode::NOT_FOUND);
    assert_eq!(json_body(del_absent).await["error_code"], "UZ-AGT-009");
    sqlx::query("UPDATE fleet.fleets SET status = 'archived' WHERE id = $1")
        .bind(fleet)
        .execute(&mut *f.db.acquire().await.expect("conn"))
        .await
        .expect("archive fleet");
    let post_archived = send(person, Method::POST, &url, Some(SESSION), &gh).await;
    assert_eq!(post_archived.status(), StatusCode::CONFLICT);
    let post_archived_body = json_body(post_archived).await;
    assert_eq!(post_archived_body["error_code"], "UZ-AGT-020");
    assert_eq!(post_archived_body["current_state"], "archived");
    let del_archived = send(&f.router(), Method::DELETE, restore, Some(&f.token), "").await;
    assert_eq!(del_archived.status(), StatusCode::CONFLICT);
    let del_archived_body = json_body(del_archived).await;
    assert_eq!(del_archived_body["error_code"], "UZ-AGT-020");
    assert_eq!(del_archived_body["current_state"], "archived");
}

/// Checkout repositories can be added, listed, and removed without approval cards.
#[tokio::test]
async fn checkout_repositories_configure_cleanly_on_the_fleet() {
    let f = Fixture::create().await;
    let disconnected_router = f.router();
    let router = connected_github_router(&f);
    let created = f.create_fleet(&router, &f.token).await;
    let fleet = created
        .pointer("/fleet/id")
        .and_then(Value::as_str)
        .expect("fleet id");
    let repos = format!("{}/repositories", f.fleet(fleet));
    assert_repository_auth_and_limit(&f, &disconnected_router, &router, fleet, &repos).await;

    let added = send(
        &router,
        Method::POST,
        &repos,
        Some(&f.token),
        r#"{"provider":"github","repository":"acme/widget","base_branch":"main"}"#,
    )
    .await;
    assert_eq!(added.status(), StatusCode::CREATED);
    let added_doc = json_body(added).await;
    let repo_id = added_doc["id"].as_str().expect("repo id");
    assert_eq!(added_doc["repository"], "acme/widget");
    assert_eq!(added_doc["base_branch"], "main");

    let listed = send(&router, Method::GET, &repos, Some(&f.token), "").await;
    assert_eq!(listed.status(), StatusCode::OK);
    let listed_doc = json_body(listed).await;
    assert_eq!(listed_doc["items"].as_array().expect("items").len(), 1);

    // Basename collision on POST returns 409.
    let collide = send(
        &router,
        Method::POST,
        &repos,
        Some(&f.token),
        r#"{"provider":"github","repository":"other/widget"}"#,
    )
    .await;
    assert_eq!(collide.status(), StatusCode::CONFLICT);

    // PATCH updates base_branch in place, then clears it back to null.
    let patched = send(
        &router,
        Method::PATCH,
        &format!("{repos}/{repo_id}"),
        Some(&f.token),
        r#"{"base_branch":"release/v2"}"#,
    )
    .await;
    assert_eq!(patched.status(), StatusCode::OK);
    assert_eq!(json_body(patched).await["base_branch"], "release/v2");

    let cleared = send(
        &router,
        Method::PATCH,
        &format!("{repos}/{repo_id}"),
        Some(&f.token),
        r#"{"base_branch":null}"#,
    )
    .await;
    assert_eq!(cleared.status(), StatusCode::OK);
    assert!(json_body(cleared).await["base_branch"].is_null());

    // PATCH absent repo -> 404.
    let absent_repo = send(
        &router,
        Method::PATCH,
        &format!("{repos}/{}", mint()),
        Some(&f.token),
        r#"{"base_branch":"main"}"#,
    )
    .await;
    assert_eq!(absent_repo.status(), StatusCode::NOT_FOUND);

    let removed = send(
        &router,
        Method::DELETE,
        &format!("{repos}/{repo_id}"),
        Some(&f.token),
        "",
    )
    .await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    // Repeat DELETE is idempotent 204.
    assert_eq!(
        send(
            &router,
            Method::DELETE,
            &format!("{repos}/{repo_id}"),
            Some(&f.token),
            ""
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_repository_absent_and_archived(&f, &router, fleet, &repos, repo_id).await;
    f.cleanup().await;
}

fn connected_github_router(f: &Fixture) -> Router {
    f.services(&Scope::ALL)
        .with_github(GithubState::Connected {
            repos: ["acme/widget", "other/widget", "acme/other"]
                .into_iter()
                .map(|full_name| GithubRepository {
                    full_name: full_name.to_owned(),
                    default_branch: "main".to_owned(),
                    private: true,
                })
                .collect(),
            branches: BTreeMap::new(),
        })
        .router()
}

async fn assert_repository_auth_and_limit(
    f: &Fixture,
    disconnected_router: &Router,
    router: &Router,
    fleet: &str,
    repos: &str,
) {
    // Disconnected GitHub org refuses POST /repositories with 409 UZ-AGT-023 + current_state.
    let disc_add = send(
        disconnected_router,
        Method::POST,
        repos,
        Some(&f.token),
        r#"{"provider":"github","repository":"acme/widget"}"#,
    )
    .await;
    assert_eq!(disc_add.status(), StatusCode::CONFLICT);
    let disc_add_doc = json_body(disc_add).await;
    assert_eq!(disc_add_doc["error_code"], "UZ-AGT-023");
    assert_eq!(disc_add_doc["current_state"], "not_connected");

    // Unauthorized GitHub repository refuses POST /repositories with 403.
    let unauth_add = send(
        router,
        Method::POST,
        repos,
        Some(&f.token),
        r#"{"provider":"github","repository":"torvalds/linux"}"#,
    )
    .await;
    assert_eq!(unauth_add.status(), StatusCode::FORBIDDEN);

    // Enforces the 50-repository per-fleet ceiling while allowing updates to existing rows.
    let fleet_uuid = Uuid7::parse(fleet).expect("fleet uuid");
    for idx in 0..50 {
        sqlx::query(
            "INSERT INTO fleet.repositories (id, fleet_id, provider, repository, created_at, updated_at) \
             VALUES ($1, $2, 'gitlab', $3, NOW(), NOW())",
        )
        .bind(mint())
        .bind(&fleet_uuid)
        .bind(format!("group/repo-{idx}"))
        .execute(&mut *f.db.acquire().await.expect("conn"))
        .await
        .expect("seed 50 repos");
    }
    let over_cap = send(
        router,
        Method::POST,
        repos,
        Some(&f.token),
        r#"{"provider":"github","repository":"acme/other"}"#,
    )
    .await;
    assert_eq!(over_cap.status(), StatusCode::BAD_REQUEST);
    assert_eq!(json_body(over_cap).await["error_code"], "UZ-REQ-001");
    let update_at_cap = send(
        router,
        Method::POST,
        repos,
        Some(&f.token),
        r#"{"provider":"gitlab","repository":"group/repo-0","base_branch":"main"}"#,
    )
    .await;
    assert_eq!(update_at_cap.status(), StatusCode::CREATED);
    sqlx::query("DELETE FROM fleet.repositories WHERE fleet_id = $1")
        .bind(&fleet_uuid)
        .execute(&mut *f.db.acquire().await.expect("conn"))
        .await
        .expect("clear seeded repos");
}

async fn assert_repository_absent_and_archived(
    f: &Fixture,
    router: &Router,
    fleet: &str,
    repos: &str,
    repo_id: &str,
) {
    let bad_repo = send(
        router,
        Method::POST,
        repos,
        Some(&f.token),
        r#"{"provider":"github","repository":"bad/path/extra"}"#,
    )
    .await;
    assert_eq!(bad_repo.status(), StatusCode::BAD_REQUEST);
    assert_eq!(json_body(bad_repo).await["error_code"], "UZ-REQ-001");
    let absent = format!(
        "{}/repositories",
        f.fleet(afd_db::test_util::mint_id().as_str())
    );
    for (method, path, body) in [
        (Method::GET, absent.as_str(), ""),
        (
            Method::POST,
            absent.as_str(),
            r#"{"provider":"github","repository":"acme/widget"}"#,
        ),
        (
            Method::PATCH,
            &format!("{absent}/{repo_id}"),
            r#"{"base_branch":"main"}"#,
        ),
        (Method::DELETE, &format!("{absent}/{repo_id}"), ""),
    ] {
        let resp = send(router, method, path, Some(&f.token), body).await;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        assert_eq!(json_body(resp).await["error_code"], "UZ-AGT-009");
    }

    sqlx::query("UPDATE fleet.fleets SET status = 'archived' WHERE id = $1")
        .bind(Uuid7::parse(fleet).expect("fleet uuid"))
        .execute(&mut *f.db.acquire().await.expect("conn"))
        .await
        .expect("archive fleet");
    for (method, path, body) in [
        (
            Method::POST,
            repos,
            r#"{"provider":"github","repository":"acme/other"}"#,
        ),
        (
            Method::PATCH,
            &format!("{repos}/{repo_id}"),
            r#"{"base_branch":"main"}"#,
        ),
        (Method::DELETE, &format!("{repos}/{repo_id}"), ""),
    ] {
        let resp = send(router, method, path, Some(&f.token), body).await;
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        assert_eq!(json_body(resp).await["error_code"], "UZ-AGT-020");
    }
}

/// Creating a fleet with initial `repositories` validates authorization and
/// binds every repository atomically before Turn 1 starts, on both JSON and
/// multipart routes.
#[tokio::test]
async fn fleet_creation_binds_initial_repositories_atomically_and_refuses_invalid_or_unauthorised()
{
    let f = Fixture::create().await;
    let collection = format!("/v1/workspaces/{}/fleets", f.workspace);

    // 1. Disconnected GitHub refuses fleet creation with 409 without creating a fleet.
    let disconnected = f
        .services(&Scope::ALL)
        .with_github(GithubState::Disconnected)
        .router();
    let disc_body = json!({
        "operation_id": mint().as_str(),
        "message": "Check repo",
        "repositories": [{ "provider": "github", "repository": "acme/web", "base_branch": "main" }]
    })
    .to_string();
    let disc_resp = send(
        &disconnected,
        Method::POST,
        &collection,
        Some(&f.token),
        &disc_body,
    )
    .await;
    assert_eq!(disc_resp.status(), StatusCode::CONFLICT);
    assert_eq!(json_body(disc_resp).await["error_code"], "UZ-AGT-023");

    // 2. Connected GitHub with acme/web and acme/api.
    let connected = f
        .services(&Scope::ALL)
        .with_github(GithubState::Connected {
            repos: vec![
                GithubRepository {
                    full_name: "acme/web".to_owned(),
                    default_branch: "main".to_owned(),
                    private: true,
                },
                GithubRepository {
                    full_name: "acme/api".to_owned(),
                    default_branch: "develop".to_owned(),
                    private: true,
                },
            ],
            branches: BTreeMap::new(),
        })
        .router();

    // Unauthorized repository -> 403; duplicate repository -> 400; basename collision -> 409 UZ-AGT-034.
    for (repos, expected, expected_code) in [
        (
            json!([{ "provider": "github", "repository": "other/secret" }]),
            StatusCode::FORBIDDEN,
            None,
        ),
        (
            json!([
                { "provider": "github", "repository": "acme/web" },
                { "provider": "github", "repository": "ACME/WEB" }
            ]),
            StatusCode::BAD_REQUEST,
            None,
        ),
        (
            json!([
                { "provider": "github", "repository": "acme/web" },
                { "provider": "gitlab", "repository": "other/web" }
            ]),
            StatusCode::CONFLICT,
            Some("UZ-AGT-034"),
        ),
    ] {
        let body = json!({
            "operation_id": mint().as_str(),
            "message": "Check repo",
            "repositories": repos
        })
        .to_string();
        let resp = send(&connected, Method::POST, &collection, Some(&f.token), &body).await;
        assert_eq!(resp.status(), expected, "{body}");
        if let Some(code) = expected_code {
            let doc = json_body(resp).await;
            assert_eq!(doc.get("error_code").and_then(Value::as_str), Some(code));
            assert_eq!(
                doc.get("current_state").and_then(Value::as_str),
                Some("basename_conflict")
            );
        }
    }

    // Zero fleets created so far!
    let count_before: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM fleet.fleets WHERE workspace_id = $1")
            .bind(&f.workspace)
            .fetch_one(&mut *f.db.acquire().await.expect("conn"))
            .await
            .expect("count");
    assert_eq!(
        count_before, 0,
        "refused creates must never create a fleet row"
    );

    assert_initial_repo_json_and_multipart_creates(&f, &connected, &collection).await;
    f.cleanup().await;
}

async fn assert_initial_repo_json_and_multipart_creates(
    f: &Fixture,
    connected: &Router,
    collection: &str,
) {
    let op = mint();
    let create_body = json!({
        "operation_id": op.as_str(),
        "model_ref": f.model,
        "message": "Audit checkout",
        "repositories": [
            { "provider": "github", "repository": "acme/web", "base_branch": "release/v1" },
            { "provider": "github", "repository": "acme/api" }
        ]
    })
    .to_string();
    let created = send(
        connected,
        Method::POST,
        collection,
        Some(&f.token),
        &create_body,
    )
    .await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let created_doc = json_body(created).await;
    assert_eq!(created_doc["replayed"], false);
    assert_eq!(
        created_doc["fleet"]["repositories"]
            .as_array()
            .expect("initial repos")
            .len(),
        2
    );

    let reordered = json!({
        "operation_id": op.as_str(),
        "model_ref": f.model,
        "message": "Audit checkout",
        "repositories": [
            { "provider": "github", "repository": "acme/api" },
            { "provider": "github", "repository": "ACME/WEB", "base_branch": "release/v1" }
        ]
    })
    .to_string();
    let replayed = send(
        connected,
        Method::POST,
        collection,
        Some(&f.token),
        &reordered,
    )
    .await;
    assert_eq!(replayed.status(), StatusCode::OK);
    assert_eq!(json_body(replayed).await["replayed"], true);

    let mutated = json!({
        "operation_id": op.as_str(),
        "model_ref": f.model,
        "message": "Audit checkout",
        "repositories": [
            { "provider": "github", "repository": "acme/web", "base_branch": "main" }
        ]
    })
    .to_string();
    let conflict = send(
        connected,
        Method::POST,
        collection,
        Some(&f.token),
        &mutated,
    )
    .await;
    assert_eq!(conflict.status(), StatusCode::CONFLICT);

    assert_initial_repo_multipart_create(f, collection).await;
}

async fn assert_initial_repo_multipart_create(f: &Fixture, collection: &str) {
    let (mp_router, _objs) = f
        .router_with_uploads_and_github(GithubState::Connected {
            repos: vec![GithubRepository {
                full_name: "acme/web".to_owned(),
                default_branch: "main".to_owned(),
                private: true,
            }],
            branches: BTreeMap::new(),
        })
        .await;
    let mp_unauth_req = json!({
        "operation_id": mint().as_str(),
        "model_ref": f.model,
        "message": "Inspect screenshot",
        "repositories": [{ "provider": "github", "repository": "other/secret" }]
    })
    .to_string();
    let mp_unauth_body = build_multipart(&[
        (
            "request",
            None,
            Some("application/json"),
            mp_unauth_req.as_bytes(),
        ),
        ("file", Some("shot.png"), Some("image/png"), TINY_PNG),
    ]);
    let mp_refused =
        Fixture::send_multipart(&mp_router, collection, &f.token, BOUNDARY, mp_unauth_body).await;
    assert_eq!(mp_refused.status(), StatusCode::FORBIDDEN);

    let mp_req = json!({
        "operation_id": mint().as_str(),
        "model_ref": f.model,
        "message": "Inspect screenshot",
        "repositories": [{ "provider": "github", "repository": "acme/web" }]
    })
    .to_string();
    let mp_body = build_multipart(&[
        ("request", None, Some("application/json"), mp_req.as_bytes()),
        ("file", Some("shot.png"), Some("image/png"), TINY_PNG),
    ]);
    let mp_created =
        Fixture::send_multipart(&mp_router, collection, &f.token, BOUNDARY, mp_body).await;
    assert_eq!(mp_created.status(), StatusCode::CREATED);
    let mp_doc = json_body(mp_created).await;
    assert_eq!(
        mp_doc["fleet"]["repositories"]
            .as_array()
            .expect("multipart initial repos")
            .len(),
        1
    );
}
