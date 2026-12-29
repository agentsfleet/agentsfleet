//! Dashboard addresses return one answer through the normal, durable chat lane.

use af_core::id::Uuid7;
use afd_db::test_util::mint_id;
use serde_json::{Value, json};

use super::{Fixtures, bind_probe, chat::Chat};
use crate::{report_seed::SLICE, requests::placement_tag};

async fn pair() -> (Chat, Uuid7) {
    let chat = Chat::open_in(Fixtures::create_isolated().await).await;
    let source = mint_id();
    let mut conn = chat.fixtures.database.acquire().await.expect("connection");
    let tenant: Uuid7 = sqlx::query_scalar("SELECT tenant_id FROM fleet.fleets WHERE id = $1")
        .bind(&chat.fleet)
        .fetch_one(&mut *conn)
        .await
        .expect("tenant");
    drop(conn);
    chat.fixtures
        .seed_fleet(
            &source,
            &chat.workspace,
            &tenant,
            &placement_tag(&chat.fleet),
        )
        .await;
    bind_probe(&chat.fixtures, &source).await;
    (chat, source)
}

async fn ask(chat: &Chat, source: &Uuid7) -> Uuid7 {
    let request = json!({"message": "Check build", "reply_to_fleet_id": source}).to_string();
    crate::queue::enqueue(
        &chat.fixtures.database,
        &chat.fleet,
        &chat.workspace,
        "steer:user_fixture",
        super::EVENT_TYPE_CHAT,
        &request,
        chat.fixtures.enrolled_at(),
    )
    .await
}

async fn pending(chat: &Chat) -> Vec<(Uuid7, String, Value)> {
    let mut conn = chat.fixtures.database.acquire().await.expect("connection");
    sqlx::query_as(
        "SELECT fleet_id, actor, request_json FROM loops.active_turns WHERE workspace_id = $1",
    )
    .bind(&chat.workspace)
    .fetch_all(&mut *conn)
    .await
    .expect("pending fleet messages")
}

#[tokio::test]
async fn addressed_answer_wakes_origin_once_without_bouncing() {
    let (mut chat, source) = pair().await;
    let question = ask(&chat, &source).await;
    let now = chat.fixtures.enrolled_at();
    let run = chat.run(&chat.runner, now).await;
    assert_eq!(run.turn_id, question);
    // A new plane handles the report after assignment. A lost receipt must be harmless.
    for _ in 0..2 {
        chat.answer(
            &chat.runner,
            &run,
            "Build failed",
            chat.fixtures.after(SLICE),
        )
        .await;
    }
    let turns = pending(&chat).await;
    assert_eq!(turns.len(), 1, "{turns:?}");
    let (fleet, actor, body) = turns.first().expect("one answer");
    assert_eq!(fleet, &source);
    assert_eq!(actor, &afd_turns::view::fleet_actor(&chat.fleet));
    assert_eq!(body.get("sender_fleet_id"), Some(&json!(chat.fleet)));
    assert_eq!(body.get("sender_turn_id"), Some(&json!(question)));
    assert!(
        body.get("message")
            .and_then(Value::as_str)
            .is_some_and(|s| s.ends_with("\nBuild failed"))
    );
    assert!(body.get("reply_to_fleet_id").is_none());

    chat.fleet = source;
    let returned = chat.run(&chat.spare, chat.fixtures.after(SLICE)).await;
    chat.answer(
        &chat.spare,
        &returned,
        "Investigating",
        chat.fixtures.after(SLICE * 2),
    )
    .await;
    assert!(
        pending(&chat).await.is_empty(),
        "a final answer must not bounce"
    );
    chat.fixtures.cleanup().await;
}

#[tokio::test]
async fn addressed_reply_skips_a_source_archived_during_inference() {
    let (chat, source) = pair().await;
    ask(&chat, &source).await;
    let run = chat.run(&chat.runner, chat.fixtures.enrolled_at()).await;
    let mut conn = chat.fixtures.database.acquire().await.expect("connection");
    sqlx::query("UPDATE fleet.fleets SET status = 'archived' WHERE id = $1")
        .bind(&source)
        .execute(&mut *conn)
        .await
        .expect("archive source");
    drop(conn);
    chat.answer(
        &chat.runner,
        &run,
        "Build passed",
        chat.fixtures.after(SLICE),
    )
    .await;
    assert!(
        pending(&chat).await.is_empty(),
        "archived source must stay idle"
    );
    chat.fixtures.cleanup().await;
}

#[tokio::test]
async fn addressed_answer_after_stop_cannot_wake_the_source() {
    let (chat, source) = pair().await;
    let question = ask(&chat, &source).await;
    let run = chat.run(&chat.runner, chat.fixtures.enrolled_at()).await;
    afd_turns::view::History::new(chat.fixtures.database.clone())
        .stop(&chat.workspace, &chat.fleet, &question)
        .await
        .expect("stop")
        .expect("the run exists");
    chat.answer(
        &chat.runner,
        &run,
        "Discard this answer",
        chat.fixtures.after(SLICE),
    )
    .await;
    assert!(
        pending(&chat).await.is_empty(),
        "cancelled answer must stay discarded"
    );
    chat.fixtures.cleanup().await;
}

#[tokio::test]
async fn addressed_request_and_unrelated_work_never_share_one_answer() {
    use af_wire::turn::{SteerDisposition, TurnKind};
    let (chat, source) = pair().await;
    let now = chat.fixtures.enrolled_at();
    chat.ask(TurnKind::Chat, "Private task", now).await;
    let unrelated = chat.run(&chat.runner, now).await;
    let turns = afd_turns::Turns::new(
        chat.fixtures.database.clone(),
        chat.fixtures.bus().clone(),
        af_crypto::entropy::Entropy::new(),
    );
    let steer = afd_turns::view::Steer::new(turns);
    let addressed = json!({"message":"Check build", "reply_to_fleet_id":source}).to_string();
    let queued = steer
        .append(
            &chat.fleet,
            &chat.workspace,
            "steer:user_fixture",
            &addressed,
            None,
        )
        .await
        .expect("separate request");
    assert_eq!(queued.placed.disposition, SteerDisposition::Queued);
    chat.answer(
        &chat.runner,
        &unrelated,
        "Private result",
        chat.fixtures.after(SLICE),
    )
    .await;
    let addressed = chat.run(&chat.runner, chat.fixtures.after(SLICE)).await;
    assert_eq!(addressed.turn_id.as_str(), queued.turn_id);
    let ordinary = steer
        .append(
            &chat.fleet,
            &chat.workspace,
            "steer:user_fixture",
            r#"{"message":"One more private task"}"#,
            None,
        )
        .await
        .expect("ordinary request");
    assert_eq!(ordinary.placed.disposition, SteerDisposition::Queued);
    chat.answer(
        &chat.runner,
        &addressed,
        "Public result",
        chat.fixtures.after(SLICE * 2),
    )
    .await;
    let turns = pending(&chat).await;
    assert_eq!(turns.len(), 2);
    assert!(turns.iter().any(|(fleet, _, body)| {
        fleet == &source
            && body
                .get("message")
                .and_then(Value::as_str)
                .is_some_and(|s| s.ends_with("\nPublic result"))
    }));
    chat.fixtures.cleanup().await;
}
