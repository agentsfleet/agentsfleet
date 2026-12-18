//! Three-step file-carrying fleet creation: file-only first messages and
//! cut-creation retry recovery over live Postgres.

use af_core::{error_code, id::Uuid7};
use afd_api_wire::fleet::CreateFleetRequest;

use super::fixture::{Fixture, now, valid};
use super::mint;

async fn insert_stored_upload(f: &Fixture, fleet_id: &Uuid7, upload_id: &Uuid7) {
    sqlx::query(
        "INSERT INTO fleet.uploads \
           (id, workspace_id, fleet_id, name, media_type, size_bytes, sha256, bucket_reference, stored_at, created_at, updated_at) \
         VALUES ($1, $2, $3, 'chart.png', 'image/png', 68, 'ab', 'ref', now(), now(), now())",
    )
    .bind(upload_id)
    .bind(&f.workspace)
    .bind(fleet_id)
    .execute(&mut *f.connection().await)
    .await
    .expect("seed stored upload");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_first_message_of_a_file_alone_starts_a_fleet() {
    let mut f = Fixture::create().await;
    let chat = f.chat_model().await;
    let operation = mint();
    let request = valid(CreateFleetRequest {
        message: String::new(),
        operation_id: operation.to_string(),
        model_ref: Some(chat.to_string()),
        name: None,
    });

    let (fleet_id, replayed) = f
        .creations
        .ensure_fleet(f.access(), &request, now())
        .await
        .expect("file-only create on chat model is allowed");
    assert!(!replayed);

    let upload_id = mint();
    insert_stored_upload(&f, &fleet_id, &upload_id).await;
    let created = f
        .creations
        .finish_first_turn(
            f.access(),
            &fleet_id,
            &operation,
            replayed,
            "",
            std::slice::from_ref(&upload_id),
        )
        .await
        .expect("finish file-only first turn");
    assert!(!created.replayed);
    assert_eq!(created.fleet.id, fleet_id);

    let saved: String =
        sqlx::query_scalar("SELECT request_json::text FROM loops.active_turns WHERE id = $1")
            .bind(&created.turn_id)
            .fetch_one(&mut *f.connection().await)
            .await
            .expect("first turn saved");
    assert_eq!(af_wire::turn::message_of(&saved), "");
    assert_eq!(
        af_wire::turn::uploads_of(&saved),
        vec![upload_id.to_string()]
    );
    assert_eq!(f.counts().await, (1, 1, 1));
    f.cleanup().await;
}

fn file_create_request(
    operation: &Uuid7,
    model: &Uuid7,
    message: &str,
) -> garde::Valid<CreateFleetRequest> {
    valid(CreateFleetRequest {
        message: message.to_owned(),
        operation_id: operation.to_string(),
        model_ref: Some(model.to_string()),
        name: None,
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_creation_cut_after_its_files_is_finished_by_its_retry() {
    let f = Fixture::create().await;
    let operation = mint();
    let request = file_create_request(&operation, &f.model, "");

    // Step 1 + Step 2 committed, then request interrupted before Step 3.
    let (fleet_id, replayed_first) = f
        .creations
        .ensure_fleet(f.access(), &request, now())
        .await
        .expect("step 1 commits shell");
    assert!(!replayed_first);
    let upload_id = mint();
    insert_stored_upload(&f, &fleet_id, &upload_id).await;
    assert_eq!(f.counts().await, (1, 1, 0), "cut creation leaves 0 turns");

    // Retry with same operation_id reuses the fleet and finishes the first turn.
    let (retry_fleet, replayed_shell) = f
        .creations
        .ensure_fleet(f.access(), &request, now())
        .await
        .expect("retry finds existing fleet");
    assert_eq!((retry_fleet, replayed_shell), (fleet_id.clone(), true));
    let ids = std::slice::from_ref(&upload_id);
    let finished = f
        .creations
        .finish_first_turn(f.access(), &fleet_id, &operation, true, "", ids)
        .await
        .expect("retry finishes first turn");
    assert_eq!((&finished.fleet.id, finished.replayed), (&fleet_id, false));
    assert_eq!(f.counts().await, (1, 1, 1));

    let replay = f
        .creations
        .finish_first_turn(f.access(), &fleet_id, &operation, true, "", ids)
        .await
        .expect("second retry replays");
    assert_eq!(
        (replay.replayed, &replay.turn_id),
        (true, &finished.turn_id)
    );

    let conflict = f
        .creations
        .finish_first_turn(f.access(), &fleet_id, &operation, true, "", &[])
        .await
        .expect_err("changed upload set must refuse 409");
    assert_eq!(conflict.code(), error_code::FLEET_REPLAY);
    f.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn json_and_multipart_creation_replays_do_not_collide_on_same_operation() {
    let f = Fixture::create().await;
    // Unfinished multipart shell retried as text-only JSON must refuse 409 (never 500).
    let op_shell = mint();
    let req_shell = file_create_request(&op_shell, &f.model, "hi");
    f.creations
        .ensure_fleet(f.access(), &req_shell, now())
        .await
        .expect("multipart shell");
    let err_shell = f
        .creations
        .create(f.access(), &req_shell, now())
        .await
        .expect_err("text retry of multipart shell must conflict");
    assert_eq!(err_shell.code(), error_code::FLEET_REPLAY);

    // Completed JSON creation retried as multipart must refuse 409 before storing uploads.
    let op_json = mint();
    let req_json = file_create_request(&op_json, &f.model, "hello");
    f.creations
        .create(f.access(), &req_json, now())
        .await
        .expect("json create");
    let err_json = f
        .creations
        .ensure_fleet(f.access(), &req_json, now())
        .await
        .expect_err("multipart retry of json create must conflict");
    assert_eq!(err_json.code(), error_code::FLEET_REPLAY);
    f.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn named_file_creation_enforces_unique_fleet_names() {
    let f = Fixture::create().await;
    let first_op = mint();
    let mut req1 = file_create_request(&first_op, &f.model, "").into_inner();
    req1.name = Some("custom-file-fleet".to_owned());
    let req1 = garde::Unvalidated::new(req1).validate().expect("valid");
    f.creations
        .ensure_fleet(f.access(), &req1, now())
        .await
        .expect("first named shell");
    let second_op = mint();
    let mut req2 = file_create_request(&second_op, &f.model, "").into_inner();
    req2.name = Some("custom-file-fleet".to_owned());
    let req2 = garde::Unvalidated::new(req2).validate().expect("valid");
    let dup = f
        .creations
        .ensure_fleet(f.access(), &req2, now())
        .await
        .expect_err("duplicate fleet name must fail");
    assert_eq!(dup.code(), error_code::AGENTSFLEET_NAME_EXISTS);
    f.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn derived_name_collision_in_ensure_fleet_retries_once() {
    use af_core::id::ENTROPY_LEN;
    use af_crypto::entropy::Entropy;
    let f = Fixture::create().await;
    let (entropy, control) = Entropy::new_mocked();
    let bus = afd_bus::test_util::lane().await.expect("lane bus");
    let turns = afd_turns::Turns::new(f.db.clone(), bus, Entropy::new());
    let creations = afd_fleet_lifecycle::Creations::new(f.db.clone(), entropy, turns);
    let ts = now();
    let (first, second) = ([3_u8; ENTROPY_LEN], [4_u8; ENTROPY_LEN]);
    let first_id = Uuid7::encode(ts, first).expect("first id");
    let first_name = format!(
        "fleet-{}",
        first_id.as_str().rsplit('-').next().expect("tail")
    );
    let mut holder = file_create_request(&mint(), &f.model, "hold").into_inner();
    holder.name = Some(first_name);
    f.creations
        .create(f.access(), &valid(holder), ts)
        .await
        .expect("holder takes derived name");
    for randomness in [first, second, first, first] {
        control.push_bytes(&randomness);
    }
    let (retried_id, replayed) = creations
        .ensure_fleet(f.access(), &file_create_request(&mint(), &f.model, ""), ts)
        .await
        .expect("second derived name succeeds");
    assert!(!replayed);
    assert_eq!(retried_id, Uuid7::encode(ts, second).expect("second id"));
    let refused = creations
        .ensure_fleet(f.access(), &file_create_request(&mint(), &f.model, ""), ts)
        .await
        .expect_err("double collision refuses");
    assert_eq!(refused.code(), error_code::AGENTSFLEET_NAME_EXISTS);
    f.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_ensure_fleet_with_same_operation_id_replays_cleanly() {
    let fixture = Fixture::create().await;
    for _ in 0..4 {
        let op = mint();
        let req = file_create_request(&op, &fixture.model, "");
        let ts = now();
        let (first, second, third, fourth) = tokio::join!(
            fixture.creations.ensure_fleet(fixture.access(), &req, ts),
            fixture.creations.ensure_fleet(fixture.access(), &req, ts),
            fixture.creations.ensure_fleet(fixture.access(), &req, ts),
            fixture.creations.ensure_fleet(fixture.access(), &req, ts),
        );
        let results = [
            first.expect("concurrent ensure_fleet 1"),
            second.expect("concurrent ensure_fleet 2"),
            third.expect("concurrent ensure_fleet 3"),
            fourth.expect("concurrent ensure_fleet 4"),
        ];
        let first_id = results.first().expect("first result").0.clone();
        assert!(results.iter().all(|(id, _)| *id == first_id));
        assert_eq!(results.iter().filter(|(_, replayed)| !*replayed).count(), 1);
    }
    fixture.cleanup().await;
}
