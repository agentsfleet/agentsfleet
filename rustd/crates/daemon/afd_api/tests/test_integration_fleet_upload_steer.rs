//! End-to-end HTTP + Postgres proof of `upload_ids` fleet/workspace scoping on
//! `POST /v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages`.
//!
//! Exercises the real Axum router, `message_steer` handler, `afd_turns::view::Steer`,
//! and `admit_one.sql`'s `fleet.uploads` check against live Postgres.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use af_core::{error_code, id::Uuid7};
use afd_db::Db;
use afd_db::test_util::{FleetSeed, SEEDED_AT, mint_id};
use afd_state::sql::FLEET_STATUS_ACTIVE;
use afd_turns::error::DETAIL_INVALID_UPLOAD;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::harness::{error_code as body_error_code, exchange};
use crate::test_integration_workspace_members::fixture::{Members, owner_scopes};

async fn seed_fleet(database: &Db, fleet: &Uuid7, workspace: &Uuid7, tenant: &Uuid7, name: &str) {
    let mut connection = database.acquire().await.expect("an API connection");
    FleetSeed::new(fleet, workspace, tenant, FLEET_STATUS_ACTIVE)
        .name(name)
        .at(SEEDED_AT)
        .insert(&mut *connection)
        .await
        .expect("extra fleet seeds");
}

async fn seed_upload(database: &Db, id: &Uuid7, workspace: &Uuid7, fleet: &Uuid7, stored: bool) {
    let mut connection = database.acquire().await.expect("an API connection");
    sqlx::query(
        "INSERT INTO fleet.uploads \
           (id, workspace_id, fleet_id, name, media_type, size_bytes, sha256, \
            bucket_reference, stored_at, created_at, updated_at) \
         VALUES ($1, $2, $3, 'note.txt', 'text/plain', 12, \
                 '0000000000000000000000000000000000000000000000000000000000000000', \
                 'uploads/test/' || $1::text, CASE WHEN $4 THEN now() ELSE NULL END, \
                 now(), now())",
    )
    .bind(id)
    .bind(workspace)
    .bind(fleet)
    .bind(stored)
    .execute(&mut *connection)
    .await
    .expect("upload row seeds");
}

fn body_detail(body: &Value) -> Option<&str> {
    body.get("detail").and_then(Value::as_str)
}

struct SeededUploads {
    source: Uuid7,
    foreign: Uuid7,
    valid: Uuid7,
    foreign_workspace: Uuid7,
    sibling_fleet: Uuid7,
    unstored: Uuid7,
    unknown: Uuid7,
}

async fn seed_upload_cases(members: &Members) -> SeededUploads {
    let database = &members.database;
    let sibling_fleet = mint_id();
    seed_fleet(
        database,
        &sibling_fleet,
        &members.john.workspace,
        &members.john.tenant,
        "sibling-fleet",
    )
    .await;
    let foreign_fleet = mint_id();
    seed_fleet(
        database,
        &foreign_fleet,
        &members.stranger.workspace,
        &members.stranger.tenant,
        "foreign-fleet",
    )
    .await;
    let ids = SeededUploads {
        source: sibling_fleet.clone(),
        foreign: foreign_fleet.clone(),
        valid: mint_id(),
        foreign_workspace: mint_id(),
        sibling_fleet: mint_id(),
        unstored: mint_id(),
        unknown: mint_id(),
    };
    seed_upload(
        database,
        &ids.valid,
        &members.john.workspace,
        &members.fleet,
        true,
    )
    .await;
    seed_upload(
        database,
        &ids.foreign_workspace,
        &members.stranger.workspace,
        &foreign_fleet,
        true,
    )
    .await;
    seed_upload(
        database,
        &ids.sibling_fleet,
        &members.john.workspace,
        &sibling_fleet,
        true,
    )
    .await;
    seed_upload(
        database,
        &ids.unstored,
        &members.john.workspace,
        &members.fleet,
        false,
    )
    .await;
    ids
}

async fn assert_valid_replay_and_conflict(
    router: &axum::Router,
    path: &str,
    token: &str,
    ids: &SeededUploads,
    database: &Db,
) {
    let op_id = mint_id().to_string();
    let valid_body = json!({
        "reply_to_fleet_id": ids.source,
        "message": "",
        "operation_id": op_id,
        "upload_ids": [ids.valid.as_str()],
    });
    let (status, accepted) = exchange(
        router,
        Method::POST,
        path,
        Some(token),
        &valid_body.to_string(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    assert_eq!(accepted.get("replayed"), Some(&json!(false)));
    let first_turn = accepted
        .get("turn_id")
        .and_then(Value::as_str)
        .expect("turn_id on accepted steer")
        .to_owned();

    sqlx::query("UPDATE fleet.fleets SET status = 'archived' WHERE id = $1")
        .bind(&ids.source)
        .execute(&mut *database.acquire().await.expect("API connection"))
        .await
        .expect("source archived after receipt loss");
    let (status, replayed) = exchange(
        router,
        Method::POST,
        path,
        Some(token),
        &valid_body.to_string(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{replayed}");
    assert_eq!(replayed.get("replayed"), Some(&json!(true)));
    assert_eq!(
        replayed.get("turn_id").and_then(Value::as_str),
        Some(first_turn.as_str())
    );

    let mut redirected = valid_body.clone();
    redirected
        .as_object_mut()
        .expect("request")
        .remove("reply_to_fleet_id");
    let (status, body) = exchange(
        router,
        Method::POST,
        path,
        Some(token),
        &redirected.to_string(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    let conflict_body = json!({
        "reply_to_fleet_id": ids.source,
        "message": "changed text under same operation_id",
        "operation_id": op_id,
        "upload_ids": [ids.valid.as_str()],
    });
    let (status, conflict) = exchange(
        router,
        Method::POST,
        path,
        Some(token),
        &conflict_body.to_string(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(
        body_error_code(&conflict),
        Some(error_code::AGENTSFLEET_OPERATION_CONFLICT.as_str())
    );
}

#[tokio::test]
async fn test_integration_steer_upload_ids_enforces_fleet_workspace_and_stored_state() {
    let members = Members::create().await;
    let router = members.live(&members.bob, owner_scopes()).await;
    let database = members.database.clone();
    let ids = seed_upload_cases(&members).await;
    let path = members.thread();

    assert_valid_replay_and_conflict(&router, &path, &members.bob.token, &ids, &database).await;
    for (source, expected) in [
        (&members.fleet, StatusCode::BAD_REQUEST),
        (&ids.foreign, StatusCode::NOT_FOUND),
        (&ids.source, StatusCode::CONFLICT),
    ] {
        let request =
            json!({"message":"Check build","reply_to_fleet_id":source,"operation_id": mint_id()});
        let (status, response) = exchange(
            &router,
            Method::POST,
            &path,
            Some(&members.bob.token),
            &request.to_string(),
        )
        .await;
        assert_eq!(status, expected, "{response}");
    }

    for (label, bad_upload) in [
        ("foreign workspace upload", &ids.foreign_workspace),
        ("sibling fleet upload in same workspace", &ids.sibling_fleet),
        ("unstored upload with stored_at IS NULL", &ids.unstored),
        ("unknown UUIDv7 upload", &ids.unknown),
    ] {
        let payload = json!({
            "message": "attach file",
            "upload_ids": [bad_upload.as_str()],
        });
        let (status, refused) = exchange(
            &router,
            Method::POST,
            &path,
            Some(&members.bob.token),
            &payload.to_string(),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{label}: {refused}");
        assert_eq!(
            body_error_code(&refused),
            Some(error_code::INVALID_REQUEST.as_str()),
            "{label}: {refused}"
        );
        assert_eq!(
            body_detail(&refused),
            Some(DETAIL_INVALID_UPLOAD),
            "{label}: {refused}"
        );
    }

    assert_eq!(
        members.admitted_actors().await.len(),
        1,
        "none of the four rejected upload_ids steers may admit a turn"
    );

    members.cleanup().await;
    let mut connection = database.acquire().await.expect("cleanup connection");
    let seeded_uploads: &[&Uuid7] = &[
        &ids.valid,
        &ids.foreign_workspace,
        &ids.sibling_fleet,
        &ids.unstored,
    ];
    sqlx::query("DELETE FROM runner.checkpoint_purges WHERE checkpoint_object_id = ANY($1)")
        .bind(seeded_uploads)
        .execute(&mut *connection)
        .await
        .expect("purge rows clean up");
}
