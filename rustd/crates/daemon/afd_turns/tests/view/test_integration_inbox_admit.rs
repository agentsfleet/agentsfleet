//! Hot `loops.active_turns` intake avoids `fleet.fleets` locks, rejects mismatched
//! payload-digest replays with a conflict, and prunes cleanly into append-only
//! `loops.done_turns` while keyset `/turns` pages stay intact.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::time::Duration;

use af_core::id::Uuid7;
use afd_turns::view::{ACTOR_MACHINE, Filter, History, Steer, next_cursor, sql};
use sqlx::Connection as _;

use crate::support::TurnsLane;

const OP_FIRST: &str = "019feca5-bc9b-72e8-b71f-e2714f6b0b01";
const OP_SECOND: &str = "019feca5-bc9b-72e8-b71f-e2714f6b0b02";
const OP_THIRD: &str = "019feca5-bc9b-72e8-b71f-e2714f6b0b03";
const BODY_ONE: &str = r#"{"message":"first message"}"#;
const BODY_TWO: &str = r#"{"message":"second message"}"#;
const BODY_THREE: &str = r#"{"message":"third message"}"#;
const BODY_ALTERED: &str = r#"{"message":"altered payload on same key"}"#;

async fn assert_replay_under_lock(lane: &TurnsLane, steer: &Steer, first_id: &Uuid7) {
    let replayed = tokio::time::timeout(
        Duration::from_secs(3),
        steer.append(
            &lane.fleet,
            &lane.workspace,
            ACTOR_MACHINE,
            BODY_ONE,
            Some(OP_FIRST),
        ),
    )
    .await
    .expect("identical replay must not block on fleet lock")
    .expect("identical replay dedups");
    assert!(replayed.replayed());
    assert_eq!(replayed.turn_id.as_str(), first_id.as_str());

    let conflict = tokio::time::timeout(
        Duration::from_secs(3),
        steer.append(
            &lane.fleet,
            &lane.workspace,
            ACTOR_MACHINE,
            BODY_ALTERED,
            Some(OP_FIRST),
        ),
    )
    .await
    .expect("conflict replay must not block on fleet lock")
    .expect_err("altered digest under same key must conflict");
    assert!(conflict.is_operation_conflict(), "{conflict}");
}

async fn admit_under_fleet_lock(lane: &TurnsLane, steer: &Steer) -> Vec<Uuid7> {
    let mut holder = lane.database.acquire().await.expect("holder connection");
    let mut tx = holder.begin().await.expect("begin fleet lock tx");
    let _: Uuid7 = sqlx::query_scalar("SELECT id FROM fleet.fleets WHERE id = $1 FOR UPDATE")
        .bind(&lane.fleet)
        .fetch_one(&mut *tx)
        .await
        .expect("lock fleet row");

    let mut ids = Vec::new();
    for (op, body) in [
        (OP_FIRST, BODY_ONE),
        (OP_SECOND, BODY_TWO),
        (OP_THIRD, BODY_THREE),
    ] {
        let steered = tokio::time::timeout(
            Duration::from_secs(3),
            steer.append(&lane.fleet, &lane.workspace, ACTOR_MACHINE, body, Some(op)),
        )
        .await
        .expect("intake must not block on fleet.fleets lock")
        .expect("admit message into loops.active_turns");
        assert!(!steered.replayed(), "fresh admission must not be replay");
        ids.push(Uuid7::parse(&steered.turn_id).expect("turn id"));
    }
    let first_id = ids.first().expect("first admitted turn");
    assert_replay_under_lock(lane, steer, first_id).await;
    tx.rollback().await.expect("release fleet lock");
    ids
}

async fn settle_all(lane: &TurnsLane, ids: &[Uuid7]) {
    let mut conn = lane.database.acquire().await.expect("settle connection");
    for (idx, id) in ids.iter().enumerate() {
        sqlx::query(
            "UPDATE loops.active_turns SET status = $2, opened_at = now(), updated_at = now() \
             WHERE id = $1",
        )
        .bind(id)
        .bind(af_core::turn::status::RECEIVED)
        .execute(&mut *conn)
        .await
        .expect("open inbox row");
        let answer = format!("answer-{idx}");
        let row = sqlx::query(sql::UPDATE_TURN_RESULT)
            .bind(&lane.fleet)
            .bind(id)
            .bind(af_core::turn::status::PROCESSED)
            .bind(&answer)
            .bind(12_i64)
            .bind(45_i64)
            .bind(Option::<&str>::None)
            .bind(af_core::turn::status::RECEIVED)
            .bind(Option::<&str>::None)
            .bind(afd_api_wire::approval::status::PENDING)
            .bind(Option::<&str>::None)
            .bind(af_core::turn::status::WAITING)
            .bind(af_wire::turn::TurnKind::Continuation.as_str())
            .fetch_optional(&mut *conn)
            .await
            .expect("archive settled turn into loops.done_turns");
        assert!(row.is_some(), "settled turn {id} must archive once");
    }
}

async fn verify_history_keyset_and_immutability(lane: &TurnsLane, ids: &[Uuid7]) {
    let mut conn = lane.database.acquire().await.expect("verify connection");
    let (inbox_count, message_count): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM loops.active_turns WHERE fleet_id = $1), \
                (SELECT count(*) FROM loops.done_turns WHERE fleet_id = $1)",
    )
    .bind(&lane.fleet)
    .fetch_one(&mut *conn)
    .await
    .expect("count inbox and messages");
    assert_eq!(
        inbox_count, 0,
        "loops.active_turns must be empty after settlement"
    );
    assert_eq!(
        message_count, 3,
        "all three settled turns live in loops.done_turns"
    );

    let mut expected = ids.to_vec();
    expected.sort_by(|a, b| b.cmp(a));
    let history = History::new(lane.database.clone());
    let filter = Filter::default();
    let page_one = history
        .page_for_workspace(&lane.workspace, Some(&lane.fleet), &filter, None, 2)
        .await
        .expect("page 1");
    assert_eq!(page_one.len(), 2);
    let cursor = next_cursor(&page_one, 2).expect("next cursor after page 1");
    let page_two = history
        .page_for_workspace(
            &lane.workspace,
            Some(&lane.fleet),
            &filter,
            Some(&cursor),
            2,
        )
        .await
        .expect("page 2");
    assert_eq!(page_two.len(), 1);
    assert!(next_cursor(&page_two, 2).is_none());

    let walked: Vec<Uuid7> = page_one
        .into_iter()
        .chain(page_two)
        .map(|row| row.turn_id)
        .collect();
    assert_eq!(
        walked, expected,
        "keyset pages serve all settled turns once"
    );

    let first_id = ids.first().expect("first settled turn");
    let mutated = sqlx::query("UPDATE loops.done_turns SET answer_text = 'tampered' WHERE id = $1")
        .bind(first_id)
        .execute(&mut *conn)
        .await;
    assert!(
        mutated.is_err(),
        "append-only loops.done_turns must refuse UPDATE"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_integration_inbox_admit_digest_conflict_and_settle_to_messages() {
    let lane = TurnsLane::open().await;
    let steer = Steer::new(lane.turns());

    let ids = admit_under_fleet_lock(&lane, &steer).await;
    settle_all(&lane, &ids).await;
    verify_history_keyset_and_immutability(&lane, &ids).await;

    let post_settle_replay = steer
        .append(
            &lane.fleet,
            &lane.workspace,
            ACTOR_MACHINE,
            BODY_ONE,
            Some(OP_FIRST),
        )
        .await
        .expect("identical replay after settlement still dedups from loops.done_turns");
    assert!(post_settle_replay.replayed());
    let first_id = ids.first().expect("first admitted turn");
    assert_eq!(post_settle_replay.turn_id.as_str(), first_id.as_str());

    let post_settle_conflict = steer
        .append(
            &lane.fleet,
            &lane.workspace,
            ACTOR_MACHINE,
            BODY_ALTERED,
            Some(OP_FIRST),
        )
        .await
        .expect_err("altered replay after settlement still conflicts");
    assert!(post_settle_conflict.is_operation_conflict());

    lane.cleanup().await;
}
