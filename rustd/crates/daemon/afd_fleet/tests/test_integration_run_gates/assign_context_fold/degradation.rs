//! Fault-isolation proofs when a folded `assignment_context.sql` dependency fails.

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_wire::memory::{MemoryDelta, Visibility};
use af_wire::turn::TurnKind;
use afd_admin::test_util::DecisionModelFixture;
use afd_db::config::DbRole;
use afd_turns::{IncomingTurn, Key, Producer};
use serde_json::json;

use super::super::chat::{ASKED_LATER, Chat, FIRST_ANSWER, FIRST_MESSAGE, FOLLOW_UP, Issued};
use super::super::decision;
use super::{seed_continuation_turn, seed_share_overlay, with_fleet_run};
use crate::recovery_seed::{incoming_turn, ledger};
use crate::report_seed::SLICE;
use crate::support::Fixtures;

async fn seed_root_steer_and_memory(chat: &Chat) -> Uuid7 {
    let turns = ledger(&chat.fixtures);
    let root = turns
        .admit(IncomingTurn {
            producer: Producer::Steer,
            key: Key::Repeated("fallback-root-steer"),
            actor: "steer:user_abc",
            event_type: TurnKind::Chat,
            request_json: &json!({ "message": FIRST_MESSAGE }).to_string(),
            ..incoming_turn(&chat.fleet, &chat.workspace, "fallback-root-steer")
        })
        .await
        .expect("admit root steer");
    let first = chat.run(&chat.runner, chat.fixtures.enrolled_at()).await;
    chat.answer_remembering(
        &chat.runner,
        &first,
        FIRST_ANSWER,
        vec![MemoryDelta {
            key: Cow::Borrowed("mem-key"),
            content: Cow::Borrowed("mem-value"),
            category: Cow::Borrowed("core"),
            visibility: Visibility::Fleet,
        }],
        chat.fixtures.after(SLICE),
    )
    .await;
    root.stored.id
}

fn assert_only_memory_degraded(answer: &serde_json::Value) {
    with_fleet_run(answer, |run| {
        assert!(
            run.memory.is_none(),
            "broken memory.window degrades to None"
        );
        assert!(run.compaction.is_some(), "healthy compaction still loads");
        assert_eq!(
            run.history.first().map(|t| t.message.as_ref()),
            Some(FIRST_MESSAGE),
            "healthy history still loads"
        );
        assert_eq!(
            run.share_overlays.len(),
            1,
            "healthy share overlays still load"
        );
    });
}

async fn verify_memory_revoke_fallback(chat: &Chat, owner: &afd_db::Db) {
    sqlx::query("REVOKE EXECUTE ON FUNCTION memory.window(uuid, uuid, boolean) FROM api_runtime")
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("revoke memory.window");

    chat.ask(TurnKind::Chat, FOLLOW_UP, chat.fixtures.after(ASKED_LATER))
        .await;
    seed_share_overlay(
        chat,
        "child-fallback",
        "agentsfleet/subagent/child-fallback",
    )
    .await;
    let assigned = chat.assign(&chat.runner).await.expect("assign");
    let answer = chat
        .fixtures
        .plane()
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 2))
        .await
        .expect("issue survives broken memory.window")
        .expect("assigned");
    assert_only_memory_degraded(&answer);

    chat.answer(
        &chat.runner,
        &Issued::from_answer(&answer),
        "recovered",
        chat.fixtures.after(SLICE * 3),
    )
    .await;
    sqlx::query("DELETE FROM loops.active_turns WHERE fleet_id = $1 AND kind = $2")
        .bind(&chat.fleet)
        .bind(TurnKind::SubagentMsg.as_str())
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("clear pending subagent overlay turn");
}

async fn verify_resumed_origin_fallback(chat: &Chat, root_turn_id: &Uuid7, expected_bytes: usize) {
    let model = DecisionModelFixture::create(&chat.fixtures.database)
        .await
        .expect("decision model");
    decision::select(&chat.fixtures, &chat.runner, Some(&model.model.id)).await;

    let cont_id = seed_continuation_turn(chat, root_turn_id).await;
    let assigned = chat
        .assign(&chat.runner)
        .await
        .expect("assign continuation");
    assert_eq!(assigned.turn_id, cont_id);
    let answer = chat
        .fixtures
        .plane()
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 4))
        .await
        .expect("issue continuation survives broken memory.window")
        .expect("assigned");
    with_fleet_run(&answer, |run| {
        assert!(
            run.memory.is_none(),
            "broken memory.window degrades to None"
        );
        let src = run
            .task_source
            .expect("origin::load fallback still resolves root task_source");
        assert_eq!(src.turn_id, root_turn_id.as_str());
        assert_eq!(src.bytes, expected_bytes);
    });
    chat.answer(
        &chat.runner,
        &Issued::from_answer(&answer),
        "cont-done",
        chat.fixtures.after(SLICE * 5),
    )
    .await;

    decision::select(&chat.fixtures, &chat.runner, None).await;
    model.finish().await.expect("cleanup decision model");
}

async fn verify_compaction_revoke_fallback(
    chat: &Chat,
    owner: &afd_db::Db,
    distinct_mem_db: &afd_db::Db,
) {
    sqlx::query("GRANT EXECUTE ON FUNCTION memory.window(uuid, uuid, boolean) TO api_runtime")
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("restore memory.window");
    sqlx::query("REVOKE SELECT ON loops.compactions FROM api_runtime")
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("revoke compactions");

    let third_id = chat
        .ask(
            TurnKind::Chat,
            "after-compaction-revoke",
            chat.fixtures.after(ASKED_LATER * 2),
        )
        .await;
    let assigned = chat.assign(&chat.runner).await.expect("assign");
    assert_eq!(assigned.turn_id, third_id);
    let mut distinct_plane = chat.fixtures.plane();
    distinct_plane.memories = afd_memory::Memories::new(distinct_mem_db.clone(), Entropy::new());
    let answer = distinct_plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 6))
        .await
        .expect("issue survives broken compactions")
        .expect("assigned");
    with_fleet_run(&answer, |run| {
        assert!(
            run.compaction.is_none(),
            "broken compactions degrades to None"
        );
        assert!(
            !run.history.is_empty(),
            "healthy history still loads through fallback"
        );
        assert!(
            run.memory.is_some(),
            "distinct memory pool still loads after fallback"
        );
    });
}

/// If the folded query fails on a live connection (e.g. one function or table loses
/// permission), `load_best_effort_fallback` isolates the fault so ONLY the broken
/// component degrades while every healthy best-effort component still loads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_assignment_context_degrades_only_broken_component_on_folded_query_error() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    let distinct_mem_db = fixtures.open(DbRole::Api).await;
    let chat = Chat::open_in(fixtures).await;

    let root_id = seed_root_steer_and_memory(&chat).await;
    verify_memory_revoke_fallback(&chat, &owner).await;

    // Resumed judged continuation while `memory.window` is revoked exercises `origin::load` fallback.
    Box::pin(verify_resumed_origin_fallback(
        &chat,
        &root_id,
        FIRST_MESSAGE.len(),
    ))
    .await;
    verify_compaction_revoke_fallback(&chat, &owner, &distinct_mem_db).await;

    distinct_mem_db.close().await;
    owner.close().await;
    chat.fixtures.cleanup().await;
}
