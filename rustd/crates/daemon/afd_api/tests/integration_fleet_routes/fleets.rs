//! A fleet is shared from its first message, and only a signed-in person
//! opens its network.

use super::fixture::{FIRST_MESSAGE, Fixture, SESSION};
use super::{json_body, mint, send, send_with_headers};
use af_core::error_code;
use axum::Router;
use http::{Method, StatusCode, header};
use serde_json::{Value, json};

/// The fleet's id and strong tag, as the create answered them.
fn created(body: &Value) -> (String, String) {
    let fleet = body["fleet"]["id"]
        .as_str()
        .expect("the fleet's id")
        .to_owned();
    let etag = body["fleet"]["etag"]
        .as_str()
        .expect("the fleet's tag")
        .to_owned();
    (fleet, etag)
}

/// `PATCH F` with `body` under `etag`, as `bearer`.
async fn patch(
    f: &Fixture,
    router: &Router,
    bearer: &str,
    fleet: &str,
    etag: &str,
    body: &Value,
) -> axum::response::Response {
    send_with_headers(
        router,
        Method::PATCH,
        &f.fleet(fleet),
        Some(bearer),
        &body.to_string(),
        &[(header::IF_MATCH, etag)],
    )
    .await
}

/// The stored network toggles of `fleet`.
async fn network(f: &Fixture, fleet: &str) -> (String, bool) {
    sqlx::query_as("SELECT http_egress, package_domains FROM fleet.fleets WHERE id = $1::uuid")
        .bind(fleet)
        .fetch_one(&mut *f.db.acquire().await.expect("a connection"))
        .await
        .expect("the fleet row reads")
}

/// Nothing is private: the moment a person's first message makes a fleet,
/// another member of the account reads it and its thread, before any run.
#[tokio::test]
async fn a_second_member_reads_a_new_fleet_at_once() {
    let f = Fixture::create().await;
    let owner = f.signed_in(f.owner.as_str());
    let body = f.create_fleet(&owner, SESSION).await;
    let (fleet, _) = created(&body);
    assert_eq!(body["fleet"]["status"], "active");
    assert_eq!(body["replayed"], false);

    let member = f.signed_in(f.member.as_str());
    let read = send(&member, Method::GET, &f.fleet(&fleet), Some(SESSION), "").await;
    assert_eq!(read.status(), StatusCode::OK);
    assert_eq!(json_body(read).await["id"], json!(fleet));
    let thread = send(
        &member,
        Method::GET,
        &format!("{}/messages", f.fleet(&fleet)),
        Some(SESSION),
        "",
    )
    .await;
    assert_eq!(thread.status(), StatusCode::OK);
    let thread = json_body(thread).await;
    assert!(
        thread.to_string().contains(FIRST_MESSAGE),
        "the member reads the first message: {thread}"
    );
    f.cleanup().await;
}

/// A signed-in person changes the fleet's network in one change, and the row
/// the next run's policy reads holds it.
#[tokio::test]
async fn a_person_opens_a_fleets_network() {
    let f = Fixture::create().await;
    let person = f.signed_in(f.owner.as_str());
    let (fleet, etag) = created(&f.create_fleet(&person, SESSION).await);
    assert_eq!(
        network(&f, &fleet).await,
        ("public".to_owned(), false),
        "a new fleet defaults to Allow all"
    );

    let body = json!({"http_egress": "restricted", "package_domains": true});
    let updated = patch(&f, &person, SESSION, &fleet, &etag, &body).await;
    assert_eq!(updated.status(), StatusCode::OK);
    let updated = json_body(updated).await;
    assert_eq!(updated["http_egress"], "restricted");
    assert_eq!(updated["package_domains"], true);
    assert_eq!(network(&f, &fleet).await, ("restricted".to_owned(), true));
    f.cleanup().await;
}

/// An API key changes a fleet's name, but never its network: 403, and the
/// fleet is unchanged.
#[tokio::test]
async fn an_api_key_cannot_open_a_fleets_network() {
    let f = Fixture::create().await;
    let key = f.router();
    let (fleet, etag) = created(&f.create_fleet(&key, &f.token).await);

    for body in [
        json!({"http_egress": "restricted"}),
        json!({"package_domains": true}),
        json!({"name": "renamed-by-key", "http_egress": "restricted"}),
    ] {
        let refused = patch(&f, &key, &f.token, &fleet, &etag, &body).await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN, "{body}");
        assert_eq!(
            json_body(refused).await["error_code"],
            error_code::AUTH_FORBIDDEN.as_str()
        );
    }
    assert_eq!(network(&f, &fleet).await, ("public".to_owned(), false));

    let renamed = patch(
        &f,
        &key,
        &f.token,
        &fleet,
        &etag,
        &json!({"name": "renamed"}),
    )
    .await;
    assert_eq!(
        renamed.status(),
        StatusCode::OK,
        "a name is not the network"
    );
    f.cleanup().await;
}

/// One pixel, as a first message attaches it.
const RED_PIXEL: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";

/// A first message that attaches an image to a model whose chat completions
/// cannot read one is a conflict that names the model, and makes no fleet.
#[tokio::test]
async fn an_image_first_message_on_a_chat_model_is_refused_naming_the_model() {
    let mut f = Fixture::create().await;
    let (chat, name) = f.chat_model().await;
    let body = json!({
        "message": FIRST_MESSAGE,
        "operation_id": mint(),
        "model_ref": chat,
        "images": [{"media_type": "image/png", "data": RED_PIXEL}],
    });

    let refused = send(
        &f.router(),
        Method::POST,
        &f.fleets(),
        Some(&f.token),
        &body.to_string(),
    )
    .await;

    assert_eq!(refused.status(), StatusCode::CONFLICT);
    let refused = json_body(refused).await;
    assert_eq!(
        refused["error_code"],
        error_code::MESSAGE_IMAGE_UNSUPPORTED.as_str()
    );
    assert_eq!(
        refused["detail"],
        format!("Model {name} cannot receive images")
    );
    let made: i64 = sqlx::query_scalar("SELECT count(*) FROM fleet.fleets WHERE workspace_id = $1")
        .bind(&f.workspace)
        .fetch_one(&mut *f.db.acquire().await.expect("a connection"))
        .await
        .expect("the workspace's fleets count");
    assert_eq!(made, 0);
    f.cleanup().await;
}

/// The same operation sent again with other text is a conflict at the state
/// the first call left, not a second fleet.
#[tokio::test]
async fn a_repeated_create_with_other_text_is_a_conflict_at_its_accepted_state() {
    let f = Fixture::create().await;
    let router = f.router();
    let operation = mint();
    let create = |message: &str| {
        json!({"message": message, "operation_id": operation, "model_ref": f.model}).to_string()
    };
    let first = send(
        &router,
        Method::POST,
        &f.fleets(),
        Some(&f.token),
        &create(FIRST_MESSAGE),
    )
    .await;
    assert_eq!(first.status(), StatusCode::CREATED);

    let changed = send(
        &router,
        Method::POST,
        &f.fleets(),
        Some(&f.token),
        &create("Something else entirely."),
    )
    .await;

    assert_eq!(changed.status(), StatusCode::CONFLICT);
    let changed = json_body(changed).await;
    assert_eq!(changed["error_code"], error_code::FLEET_REPLAY.as_str());
    assert_eq!(changed["current_state"], "accepted");
    f.cleanup().await;
}

/// A signed-in tenant member deletes a fleet with its current `If-Match` tag,
/// and a tenant model entry still referenced by a fleet refuses deletion as in use.
#[tokio::test]
async fn signed_in_fleet_delete_and_in_use_model_entry_refusal() {
    let f = Fixture::create().await;
    let owner = f.signed_in(f.owner.as_str());
    let body = f.create_fleet(&owner, SESSION).await;
    let (fleet, etag) = created(&body);

    let in_use = send(
        &f.router(),
        Method::DELETE,
        &format!("/v1/tenants/me/models/{}", f.model),
        Some(&f.token),
        "",
    )
    .await;
    assert_eq!(in_use.status(), StatusCode::CONFLICT);
    let in_use_body = json_body(in_use).await;
    assert_eq!(
        in_use_body["error_code"],
        error_code::MODELS_DELETE_IN_USE.as_str()
    );

    let deleted = send_with_headers(
        &owner,
        Method::DELETE,
        &f.fleet(&fleet),
        Some(SESSION),
        "",
        &[(header::IF_MATCH, etag.as_str())],
    )
    .await;
    assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
    f.cleanup().await;
}
