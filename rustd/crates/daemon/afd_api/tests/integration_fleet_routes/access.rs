//! What a fleet inherits from its workspace can be restricted per fleet and
//! restored either through an `access_restore` approval card or directly via
//! `DELETE /access-restrictions/{id}` (which atomically resolves any open
//! restore card). Checkout repositories are plain fleet configuration.

use super::fixture::{Fixture, SESSION};
use super::{json_body, send};
use af_core::id::Uuid7;
use afd_api_wire::access::namespace;
use afd_approval::{AccessRestrictions, Requested, ResourceKind, Wanted};
use axum::Router;
use http::{Method, StatusCode};
use serde_json::{Value, json};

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
    let router = f.router();
    let created = f.create_fleet(&router, &f.token).await;
    let fleet = created
        .pointer("/fleet/id")
        .and_then(Value::as_str)
        .expect("fleet id");
    let repos = format!("{}/repositories", f.fleet(fleet));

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
    // Invalid body -> 400 UZ-REQ-001; absent fleet -> 404 UZ-AGT-009 across GET/POST/DELETE.
    let bad_repo = send(
        &router,
        Method::POST,
        &repos,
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
        (Method::DELETE, &format!("{absent}/{repo_id}"), ""),
    ] {
        let resp = send(&router, method, path, Some(&f.token), body).await;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        assert_eq!(json_body(resp).await["error_code"], "UZ-AGT-009");
    }
    f.cleanup().await;
}
