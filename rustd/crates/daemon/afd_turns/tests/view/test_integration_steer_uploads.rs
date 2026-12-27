//! Real Postgres proof of `admit_one.sql`'s `fleet.uploads` tenant, fleet,
//! and `stored_at` scoping on `Steer::append`.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::error::Error as _;

use af_core::{error_code, id::Uuid7};
use afd_db::Db;
use afd_db::test_util::{FleetSeed, SEEDED_AT, mint_id};
use afd_state::sql::FLEET_STATUS_ACTIVE;
use afd_turns::error::DETAIL_INVALID_UPLOAD;
use afd_turns::view::{ACTOR_MACHINE, Steer};
use serde_json::json;

use crate::support::TurnsLane;
use crate::test_integration_steer_retry::queued_ids;

async fn seed_upload(database: &Db, id: &Uuid7, workspace: &Uuid7, fleet: &Uuid7, stored: bool) {
    let mut connection = database.acquire().await.expect("a lane connection");
    sqlx::query(
        "INSERT INTO fleet.uploads \
           (id, workspace_id, fleet_id, name, media_type, size_bytes, sha256, \
            bucket_reference, stored_at, created_at, updated_at) \
         VALUES ($1, $2, $3, 'clip.txt', 'text/plain', 8, \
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

struct UploadFixture {
    valid: Uuid7,
    foreign_workspace: Uuid7,
    sibling_fleet: Uuid7,
    unstored: Uuid7,
    unknown: Uuid7,
}

async fn seed_upload_fixture(lane: &TurnsLane, foreign: &TurnsLane) -> UploadFixture {
    let sibling_fleet = mint_id();
    let mut connection = lane.connection().await;
    FleetSeed::new(
        &sibling_fleet,
        &lane.workspace,
        &lane.tenant,
        FLEET_STATUS_ACTIVE,
    )
    .name("sibling-upload-fleet")
    .at(SEEDED_AT)
    .insert(&mut *connection)
    .await
    .expect("sibling fleet seeds");
    drop(connection);

    let fixture = UploadFixture {
        valid: mint_id(),
        foreign_workspace: mint_id(),
        sibling_fleet: mint_id(),
        unstored: mint_id(),
        unknown: mint_id(),
    };
    seed_upload(
        &lane.database,
        &fixture.valid,
        &lane.workspace,
        &lane.fleet,
        true,
    )
    .await;
    seed_upload(
        &foreign.database,
        &fixture.foreign_workspace,
        &foreign.workspace,
        &foreign.fleet,
        true,
    )
    .await;
    seed_upload(
        &lane.database,
        &fixture.sibling_fleet,
        &lane.workspace,
        &sibling_fleet,
        true,
    )
    .await;
    seed_upload(
        &lane.database,
        &fixture.unstored,
        &lane.workspace,
        &lane.fleet,
        false,
    )
    .await;
    fixture
}

async fn assert_valid_steer_and_replay(steer: &Steer, lane: &TurnsLane, valid: &Uuid7) {
    let op_id = mint_id().to_string();
    let valid_payload = json!({
        "message": "",
        "uploads": [valid.as_str()],
    })
    .to_string();

    let first = steer
        .append(
            &lane.fleet,
            &lane.workspace,
            ACTOR_MACHINE,
            &valid_payload,
            Some(&op_id),
        )
        .await
        .expect("valid stored upload admits with empty message");
    assert!(!first.replayed());

    let replayed = steer
        .append(
            &lane.fleet,
            &lane.workspace,
            ACTOR_MACHINE,
            &valid_payload,
            Some(&op_id),
        )
        .await
        .expect("identical upload steer replays");
    assert!(replayed.replayed());
    assert_eq!(replayed.turn_id, first.turn_id);

    let altered_payload = json!({
        "message": "changed caption",
        "uploads": [valid.as_str()],
    })
    .to_string();
    let conflict = steer
        .append(
            &lane.fleet,
            &lane.workspace,
            ACTOR_MACHINE,
            &altered_payload,
            Some(&op_id),
        )
        .await
        .expect_err("reused operation_id with altered payload conflicts");
    assert!(conflict.is_operation_conflict(), "{conflict}");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_integration_steer_uploads_enforce_fleet_workspace_and_stored_at() {
    let lane = TurnsLane::open().await;
    let foreign = TurnsLane::open().await;
    let fixture = seed_upload_fixture(&lane, &foreign).await;
    let steer = Steer::new(lane.turns());

    assert_valid_steer_and_replay(&steer, &lane, &fixture.valid).await;

    for (label, bad_upload) in [
        ("foreign workspace upload", &fixture.foreign_workspace),
        ("sibling fleet upload", &fixture.sibling_fleet),
        ("unstored upload", &fixture.unstored),
        ("unknown upload", &fixture.unknown),
    ] {
        let payload = json!({
            "message": "attach",
            "uploads": [bad_upload.as_str()],
        })
        .to_string();
        let refused = steer
            .append(&lane.fleet, &lane.workspace, ACTOR_MACHINE, &payload, None)
            .await
            .expect_err("invalid upload must be refused");
        assert_eq!(refused.code(), error_code::INVALID_REQUEST, "{label}");
        assert_eq!(refused.detail(), DETAIL_INVALID_UPLOAD, "{label}");
        let ledger_error = refused
            .source()
            .and_then(|source| source.downcast_ref::<afd_turns::Error>())
            .expect("refusal wraps afd_turns::Error");
        assert!(
            ledger_error.is_invalid_upload(),
            "{label}: expected InvalidUpload, got {ledger_error}"
        );
    }

    assert_eq!(
        queued_ids(&lane).await.len(),
        1,
        "rejected upload steers must not insert rows"
    );

    lane.cleanup().await;
    foreign.cleanup().await;
}
