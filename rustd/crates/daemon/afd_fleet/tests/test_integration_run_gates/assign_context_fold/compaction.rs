//! Corrupt compaction fallback, validation mismatch recovery, and off-pool fallbacks.

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use af_core::id::Uuid7;
use af_core::turn::status;
use af_crypto::entropy::Entropy;
use af_wire::memory::{MemoryDelta, Visibility};
use af_wire::turn::TurnKind;
use afd_db::config::DbRole;
use afd_db::test_util::mint_id;
use afd_fleet::run::history::{CallRow, FinishedTurn, Thread};
use afd_turns::view::Cursor;
use serde_json::json;

use super::super::chat::{ASKED_LATER, Chat, FIRST_ANSWER, FIRST_MESSAGE, FOLLOW_UP, Issued};
use super::{matching_checkpoint_json, seed_done_turn_with_call, with_fleet_run};
use crate::report_seed::SLICE;
use crate::seed::ACTOR;
use crate::support::Fixtures;

#[derive(Debug)]
struct CustomThread {
    calls: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl Thread for CustomThread {
    async fn finished_before(
        &self,
        _workspace: &Uuid7,
        _fleet: &Uuid7,
        _at: &Cursor,
        _after_sequence: Option<i64>,
        _limit: i64,
    ) -> afd_fleet::Result<Vec<FinishedTurn>> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        Ok(vec![FinishedTurn {
            turn_id: mint_id(),
            created_at: af_core::clock::now(),
            sequence: 1,
            actor: ACTOR.to_owned(),
            kind: TurnKind::Chat.as_str().to_owned(),
            status: status::PROCESSED.to_owned(),
            failure_reason: None,
            request_json: r#"{"message":"from-custom-thread"}"#.to_owned(),
            answer_text: Some("custom-answer".to_owned()),
            durable_task_id: None,
            task_title: None,
        }])
    }

    async fn calls_of_turns(
        &self,
        _workspace: &Uuid7,
        _fleet: &Uuid7,
        _turns: &[Uuid7],
        _max_bytes: usize,
    ) -> afd_fleet::Result<Vec<CallRow>> {
        Ok(Vec::new())
    }

    fn page_turns(&self) -> i64 {
        10
    }
}

fn set_json_field(doc: &mut serde_json::Value, key: &str, value: serde_json::Value) {
    doc.as_object_mut()
        .expect("json object")
        .insert(key.to_owned(), value);
}

async fn seed_probe_and_two_turns(chat: &Chat) -> (Issued, i64) {
    chat.ask(TurnKind::Chat, "probe", chat.fixtures.enrolled_at())
        .await;
    let probe = chat.run(&chat.runner, chat.fixtures.enrolled_at()).await;
    chat.answer(&chat.runner, &probe, "probed", chat.fixtures.after(SLICE))
        .await;

    let (_, seq1) = seed_done_turn_with_call(
        chat,
        "turn-1",
        "ans-1",
        "tool-1",
        chat.fixtures.after(Duration::from_secs(20)),
    )
    .await;
    let (_, _) = seed_done_turn_with_call(
        chat,
        "turn-2",
        "ans-2",
        "tool-2",
        chat.fixtures.after(Duration::from_secs(21)),
    )
    .await;
    (probe, seq1)
}

async fn verify_corrupt_cast_fallback(chat: &Chat, probe: &Issued) {
    let mut conn = chat.fixtures.database.acquire().await.expect("conn");
    let saved_at = jiff_sqlx::Timestamp::from(chat.fixtures.after(Duration::from_secs(25)));
    let mut corrupt_cast = matching_checkpoint_json(chat, probe, 1);
    set_json_field(&mut corrupt_cast, "covered_through", json!("not-a-bigint"));
    sqlx::query(
        "INSERT INTO loops.compactions \
         (thread_id, resource_version, document, created_at, updated_at) \
         VALUES ($1, 1, $2, $3, $3)",
    )
    .bind(&chat.fleet)
    .bind(&corrupt_cast)
    .bind(saved_at)
    .execute(&mut *conn)
    .await
    .expect("seed non-numeric covered_through");

    chat.ask(
        TurnKind::Chat,
        "after-cast",
        chat.fixtures.after(ASKED_LATER),
    )
    .await;
    let after_cast = chat.run(&chat.runner, chat.fixtures.after(SLICE * 2)).await;
    assert!(after_cast.compaction.is_none());
    let msgs_a: Vec<&str> = after_cast.history.iter().map(|(m, _)| m.as_str()).collect();
    assert!(
        msgs_a.contains(&"turn-1") && msgs_a.contains(&"turn-2"),
        "{msgs_a:?}"
    );
    chat.answer(
        &chat.runner,
        &after_cast,
        "ok",
        chat.fixtures.after(SLICE * 3),
    )
    .await;
}

/// Valid numeric `covered_through` with matching identity applies `sequence > seq1` in SQL,
/// while an invalid `source_digest` fails `Checkpoint::validate_document()` in Rust and
/// forces a full uncompacted history re-read.
async fn verify_invalid_digest_fallback(chat: &Chat, probe: &Issued, seq1: i64) {
    let mut conn = chat.fixtures.database.acquire().await.expect("conn");
    let mut invalid_digest =
        matching_checkpoint_json(chat, probe, u64::try_from(seq1).expect("pos"));
    set_json_field(&mut invalid_digest, "source_digest", json!("not-64-hex"));
    sqlx::query("UPDATE loops.compactions SET document = $2 WHERE thread_id = $1")
        .bind(&chat.fleet)
        .bind(&invalid_digest)
        .execute(&mut *conn)
        .await
        .expect("seed invalid digest");

    chat.ask(
        TurnKind::Chat,
        "after-invalid-digest",
        chat.fixtures.after(ASKED_LATER * 2),
    )
    .await;
    let after_invalid = chat.run(&chat.runner, chat.fixtures.after(SLICE * 4)).await;
    assert!(after_invalid.compaction.is_none());
    let msgs_b: Vec<&str> = after_invalid
        .history
        .iter()
        .map(|(m, _)| m.as_str())
        .collect();
    assert!(
        msgs_b.contains(&"turn-1") && msgs_b.contains(&"turn-2"),
        "validation mismatch must recover pre-watermark turn-1: {msgs_b:?}"
    );
}

/// Corrupt `covered_through` JSONB never crashes SQL (`'^[0-9]{1,18}$'` cast guard), and
/// a row whose watermark SQL applied but Rust's `Checkpoint::validate_document()` rejects
/// cleanly re-reads full uncompacted history.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_assignment_context_handles_corrupt_compaction_and_validation_mismatch() {
    let fixtures = Fixtures::create_isolated().await;
    let chat = Chat::open_in(fixtures).await;
    let (probe, seq1) = seed_probe_and_two_turns(&chat).await;

    verify_corrupt_cast_fallback(&chat, &probe).await;
    verify_invalid_digest_fallback(&chat, &probe, seq1).await;

    chat.fixtures.cleanup().await;
}

async fn seed_first_turn_with_off_pool_memory(chat: &Chat) {
    chat.ask(TurnKind::Chat, FIRST_MESSAGE, chat.fixtures.enrolled_at())
        .await;
    let first = chat.run(&chat.runner, chat.fixtures.enrolled_at()).await;
    chat.answer_remembering(
        &chat.runner,
        &first,
        FIRST_ANSWER,
        vec![MemoryDelta {
            key: Cow::Borrowed("off-pool-key"),
            content: Cow::Borrowed("off-pool-value"),
            category: Cow::Borrowed("core"),
            visibility: Visibility::Fleet,
        }],
        chat.fixtures.after(SLICE),
    )
    .await;
}

/// Distinct memory pool (`!memories.uses_pool`) and custom `Thread` fake
/// (`page_turns_for_pool == None`) skip those branches in `assignment_context.sql`,
/// release `ContextConn`, and serve both cleanly off-pool.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_assignment_context_distinct_memory_pool_and_custom_thread_fallback() {
    let fixtures = Fixtures::create_isolated().await;
    let memory_db = fixtures.open(DbRole::Api).await;
    let chat = Chat::open_in(fixtures).await;

    seed_first_turn_with_off_pool_memory(&chat).await;
    chat.ask(TurnKind::Chat, FOLLOW_UP, chat.fixtures.after(ASKED_LATER))
        .await;
    let assigned = chat.assign(&chat.runner).await.expect("assign");

    let calls = Arc::new(AtomicUsize::new(0));
    let mut plane = chat.fixtures.plane();
    plane.memories = afd_memory::Memories::new(memory_db.clone(), Entropy::new());
    plane.thread = Arc::new(CustomThread {
        calls: Arc::clone(&calls),
    });
    assert!(!plane.memories.uses_pool(&chat.fixtures.database));

    let mem_acquires_before = memory_db.acquires();
    let answer = plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 2))
        .await
        .expect("issue")
        .expect("assigned");
    let mem_acquires = memory_db.acquires() - mem_acquires_before;

    with_fleet_run(&answer, |run| {
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert_eq!(
            run.history.first().map(|t| t.message.as_ref()),
            Some("from-custom-thread")
        );
        let mem = run.memory.expect("distinct memory pool served window");
        assert_eq!(
            mem.memory.first().map(|m| m.key.as_ref()),
            Some("off-pool-key")
        );
    });
    assert!(
        mem_acquires >= 1,
        "distinct memory pool must serve off-pool fallback (acquires={mem_acquires})"
    );

    memory_db.close().await;
    chat.fixtures.cleanup().await;
}
