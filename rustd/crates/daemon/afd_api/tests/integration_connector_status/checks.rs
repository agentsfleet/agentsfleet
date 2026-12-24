//! The seven things the status walk asserts, one function each.
//!
//! The walk itself is one test — it shares a database lane and a seeded
//! workspace, so splitting it into seven tests would mean seeding seven times.
//! What CAN be split is the assertions, and they read better named than
//! inlined. A child module rather than a sibling because each one reaches
//! into [`super::Fixture`], whose fields stay private to the parent.

#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use std::collections::BTreeMap;

use super::*;

/// The sealed handle opens, carries its marker, and names itself.
pub(super) async fn a_held_handle_reads_as_connected(router: &axum::Router, fixture: &Fixture) {
    let read = send(
        router,
        Method::GET,
        &fixture.one(HELD),
        Some(&fixture.token),
        "",
    )
    .await;
    let status = read.status();
    let document = json_body(read).await;
    assert_eq!(status, StatusCode::OK, "{document}");
    assert_eq!(
        document.get("status").and_then(Value::as_str),
        Some(STATUS_CONNECTED),
        "{document}"
    );
    assert_eq!(
        document.get("label").and_then(Value::as_str),
        Some(LABEL),
        "the label is what a person recognises the connection by: {document}"
    );
}

/// A provider whose key the vault holds nothing under is absent, not an error.
pub(super) async fn a_provider_with_no_handle_reads_as_not_connected(
    router: &axum::Router,
    fixture: &Fixture,
) {
    let read = send(
        router,
        Method::GET,
        &fixture.one(UNHELD),
        Some(&fixture.token),
        "",
    )
    .await;
    let status = read.status();
    let document = json_body(read).await;
    assert_eq!(status, StatusCode::OK, "{document}");
    assert_eq!(
        document.get("status").and_then(Value::as_str),
        Some(STATUS_NOT_CONNECTED),
        "{document}"
    );
}

/// Every published app, as the table holds it.
async fn published(fixture: &Fixture) -> BTreeMap<String, Value> {
    let mut connection = fixture.database.acquire().await.expect("an API connection");
    let rows: Vec<(String, Value)> =
        sqlx::query_as("SELECT provider, manifest FROM connector.apps")
            .fetch_all(&mut *connection)
            .await
            .expect("the published apps read");
    rows.into_iter().collect()
}

/// A card says what its app's row says.
fn assert_card_is_its_row(card: &Value, manifest: &Value) {
    for (shown, listed) in [
        (card.get("display_name"), manifest.get("name")),
        (card.get("description"), manifest.get("description")),
        (card.get("keywords"), manifest.get("keywords")),
        (card.get("retired"), manifest.get("retired")),
        (card.pointer("/mcp/resource"), manifest.get("resource")),
    ] {
        assert_eq!(shown, listed, "{card}");
    }
}

/// One workspace response includes a card for every published app and its public
/// connection label. The stored token never leaves the vault-backed service.
pub(super) async fn the_catalogue_marks_only_what_is_held(
    router: &axum::Router,
    fixture: &Fixture,
) {
    // Other suites publish apps in this lane, so the table is read on both sides.
    let before = published(fixture).await;
    let listed = send(
        router,
        Method::GET,
        &fixture.all(),
        Some(&fixture.token),
        "",
    )
    .await;
    let after = published(fixture).await;
    let status = listed.status();
    let document = json_body(listed).await;
    assert_eq!(status, StatusCode::OK, "{document}");
    assert!(!document.to_string().contains("private-value"));
    let rows = document.as_array().expect("the catalogue is a bare array");
    for (id, manifest) in &before {
        let offered = manifest.get("retired") == Some(&Value::Bool(false)) || id == HELD.id();
        let shown = rows.iter().any(|row| row["id"] == id.as_str());
        assert_eq!(shown, offered, "`{id}` in {document}");
    }
    for row in rows {
        let id = row
            .get("id")
            .and_then(Value::as_str)
            .expect("a row names its provider");
        assert_card_is_its_row(row, after.get(id).expect("every card is a published app"));
        assert_eq!(
            row.get("label").and_then(Value::as_str),
            (id == HELD.id()).then_some(LABEL)
        );
        let connected = row.get("connected").and_then(Value::as_bool);
        assert_eq!(
            connected,
            Some(id == HELD.id()),
            "`{id}` is connected exactly when its handle is held: {document}"
        );
    }
}

/// A disconnect removes the handle AND the routing row, and a second press is
/// still 204.
///
/// The row is the half a vault read cannot see: an ingress resolves the
/// provider account to a workspace through `connector.installs`, so a
/// disconnect that removed only the handle would leave deliveries routing to a
/// workspace that can no longer answer them. Nothing here reaches a vendor —
/// the disconnect path holds no HTTP client — which is what "leaves the
/// external app alone" means in code rather than in prose.
pub(super) async fn a_disconnect_removes_the_handle_and_repeats_harmlessly(
    router: &axum::Router,
    fixture: &Fixture,
) {
    assert_eq!(
        fixture.routed(HELD, ROUTED_ACCOUNT).await,
        1,
        "the fixture routes the held account before the disconnect"
    );
    let gone = send(
        router,
        Method::DELETE,
        &fixture.one(HELD),
        Some(&fixture.token),
        "",
    )
    .await;
    assert_eq!(gone.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        fixture.routed(HELD, ROUTED_ACCOUNT).await,
        0,
        "the reverse-routing row went with the handle"
    );

    let read = send(
        router,
        Method::GET,
        &fixture.one(HELD),
        Some(&fixture.token),
        "",
    )
    .await;
    let document = json_body(read).await;
    assert_eq!(
        document.get("status").and_then(Value::as_str),
        Some(STATUS_NOT_CONNECTED),
        "the handle the disconnect removed must not still read: {document}"
    );

    // Idempotent in the way a delete is asked to be. A 404 for the second press
    // would make a person believe their first one had failed.
    let again = send(
        router,
        Method::DELETE,
        &fixture.one(HELD),
        Some(&fixture.token),
        "",
    )
    .await;
    assert_eq!(again.status(), StatusCode::NO_CONTENT);
}

/// A Disconnect a model entry still names is a conflict naming its state.
///
/// The client is told to remove the entry first, in the shape the vault's own
/// delete uses, and nothing about the connection moves: the handle still reads
/// and its routing row is still there.
pub(super) async fn a_disconnect_a_model_entry_still_names_is_a_conflict(
    router: &axum::Router,
    fixture: &Fixture,
) {
    let entry = fixture.reference_handle(HELD).await;
    let refused = send(
        router,
        Method::DELETE,
        &fixture.one(HELD),
        Some(&fixture.token),
        "",
    )
    .await;
    let status = refused.status();
    let document = json_body(refused).await;
    assert_eq!(status, StatusCode::CONFLICT, "{document}");
    assert_eq!(
        document.get("error_code").and_then(Value::as_str),
        Some(af_core::error_code::SECRET_REFERENCED_BY_MODEL_ENTRIES.as_str()),
        "{document}"
    );
    assert_eq!(
        document.get("current_state").and_then(Value::as_str),
        Some(STATE_REFERENCED),
        "the conflict names the state that refuses it: {document}"
    );
    assert_eq!(
        fixture.routed(HELD, ROUTED_ACCOUNT).await,
        1,
        "a refused Disconnect leaves the routing row"
    );
    a_held_handle_reads_as_connected(router, fixture).await;
    fixture.drop_entry(&entry).await;
}

/// Deleting a connection's credential by name through the secrets route is a
/// Disconnect: the routing row goes with it.
///
/// The secrets route was the side door. A plain vault delete there removed the
/// handle and skipped the workspace's turn and the routing rows, leaving
/// inbound events routed to a workspace with no credential to answer them.
pub(super) async fn deleting_the_secret_by_name_disconnects_it(
    router: &axum::Router,
    fixture: &Fixture,
) {
    fixture.seal_handle(HELD, &handle()).await;
    fixture.route(HELD, ROUTED_ACCOUNT).await;
    a_held_handle_reads_as_connected(router, fixture).await;

    let secret = format!(
        "/v1/workspaces/{}/secrets/{}",
        fixture.workspace,
        HELD.grant_key()
    );
    // A model entry still naming it refuses the delete in this route's own
    // words, counting the entries, and leaves the connection whole.
    let entry = fixture.reference_handle(HELD).await;
    let refused = send(router, Method::DELETE, &secret, Some(&fixture.token), "").await;
    let status = refused.status();
    let document = json_body(refused).await;
    assert_eq!(status, StatusCode::CONFLICT, "{document}");
    assert_eq!(
        document.get("detail").and_then(Value::as_str),
        Some(afd_connector::error::detail::GRANT_STILL_REFERENCED),
        "{document}"
    );
    assert_eq!(
        fixture.routed(HELD, ROUTED_ACCOUNT).await,
        1,
        "a refused delete leaves the routing row"
    );
    fixture.drop_entry(&entry).await;

    let gone = send(router, Method::DELETE, &secret, Some(&fixture.token), "").await;
    assert_eq!(gone.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        fixture.routed(HELD, ROUTED_ACCOUNT).await,
        0,
        "the secrets route must take the routing row with the handle"
    );

    let read = send(
        router,
        Method::GET,
        &fixture.one(HELD),
        Some(&fixture.token),
        "",
    )
    .await;
    let document = json_body(read).await;
    assert_eq!(
        document.get("status").and_then(Value::as_str),
        Some(STATUS_NOT_CONNECTED),
        "the deleted connection must not still read: {document}"
    );
}

/// A workspace secret sharing a provider's name is not a connection.
pub(super) async fn a_secret_that_is_not_a_connector_handle_is_not_a_connection(
    router: &axum::Router,
    fixture: &Fixture,
) {
    fixture
        .seal_secret(
            HELD.grant_key(),
            r#"{"token":"an ordinary workspace secret"}"#,
        )
        .await;

    let read = send(
        router,
        Method::GET,
        &fixture.one(HELD),
        Some(&fixture.token),
        "",
    )
    .await;
    let document = json_body(read).await;
    assert_eq!(
        document.get("status").and_then(Value::as_str),
        Some(STATUS_NOT_CONNECTED),
        "an envelope with no `integration` marker is somebody's own secret, and \
         offering a disconnect for it would delete something they stored: \
         {document}"
    );
    let listed = send(
        router,
        Method::GET,
        &fixture.all(),
        Some(&fixture.token),
        "",
    )
    .await;
    let document = json_body(listed).await;
    assert!(
        document
            .as_array()
            .expect("the catalogue is an array")
            .iter()
            .all(|row| row["connected"] == false && row["label"].is_null())
    );
}

/// A stored Slack connector handle, as `land` writes one (token-only in vault;
/// public display metadata lives in `connector.installs.metadata`).
pub(super) fn handle() -> String {
    r#"{"bot_token":"private-value"}"#.to_owned()
}
