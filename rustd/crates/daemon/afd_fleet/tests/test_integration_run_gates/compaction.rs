//! Chat assignment pushes saved compaction inline and filters history
//! to turns strictly after `covered_through` when the identity matches.

use std::time::Duration;

use af_context::Checkpoint;
use af_wire::context::{CHAT_ESTIMATOR, fixed_chat_prompt};
use af_wire::turn::TurnKind;

use super::chat::{ASKED_LATER, Chat, Issued};
use crate::report_seed::SLICE;

fn matching_checkpoint(chat: &Chat, probe: &Issued, covered: u64) -> Checkpoint {
    let measured = serde_json::to_vec(&(
        CHAT_ESTIMATOR,
        probe.context_model.as_str(),
        probe.inference.as_ref(),
        probe.model_context_tokens,
    ))
    .expect("serialize model identity");
    serde_json::from_value(serde_json::json!({
        "format_version": 1,
        "identity": {
            "scope": afd_turns::context::fleet_identity(chat.fleet()),
            "model": af_core::etag::sha256_hex(&measured),
            "pinned": af_core::etag::sha256_hex(fixed_chat_prompt(&probe.fleet_name).as_bytes()),
        },
        "generation": 1,
        "covered_through": covered,
        "source_digest": "a".repeat(64),
        "summary": {
            "goal": "summary through 95",
            "constraints": [],
            "decisions": [],
            "completed": [],
            "remaining": [],
            "references": [],
        },
    }))
    .expect("valid checkpoint document")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_integration_chat_history_skips_turns_covered_by_compaction() {
    let chat = Chat::open().await;
    for index in 1_u64..=100 {
        let message = format!("turn-{index}");
        let answer = format!("ans-{index}");
        let at = chat
            .fixtures
            .after(Duration::from_millis(index.saturating_mul(10)));
        chat.finished(&message, &answer, at).await;
    }

    let probe_at = chat.fixtures.after(Duration::from_secs(10));
    chat.ask(TurnKind::Chat, "probe", probe_at).await;
    let probe = chat.run(&chat.runner, probe_at).await;
    let empty = probe
        .compaction
        .as_ref()
        .expect("chat assignment pushes empty compaction state inline");
    assert_eq!(empty.resource_version, 0);
    assert!(empty.checkpoint.is_none());
    chat.answer(&chat.runner, &probe, "probed", chat.fixtures.after(SLICE))
        .await;

    let mut connection = chat
        .fixtures
        .database
        .acquire()
        .await
        .expect("a connection");
    let seq_95: i64 = sqlx::query_scalar(
        "SELECT sequence FROM loops.done_turns \
         WHERE fleet_id = $1 AND request_json->>'message' = 'turn-95'",
    )
    .bind(chat.fleet())
    .fetch_one(&mut *connection)
    .await
    .expect("sequence of turn-95");
    let covered = u64::try_from(seq_95).expect("positive turn sequence");
    let mut checkpoint = matching_checkpoint(&chat, &probe, covered);
    let saved_at = jiff_sqlx::Timestamp::from(chat.fixtures.after(SLICE));
    sqlx::query(
        "INSERT INTO loops.compactions \
            (thread_id, resource_version, document, created_at, updated_at) \
         VALUES ($1, 1, $2, $3, $3)",
    )
    .bind(chat.fleet())
    .bind(sqlx::types::Json(&checkpoint))
    .bind(saved_at)
    .execute(&mut *connection)
    .await
    .expect("insert matching compaction");

    let next_at = chat.fixtures.after(ASKED_LATER);
    chat.ask(TurnKind::Chat, "after-compaction", next_at).await;
    let issued = chat.run(&chat.runner, chat.fixtures.after(SLICE * 2)).await;
    let inline = issued
        .compaction
        .as_ref()
        .expect("matching compaction pushed inline");
    assert_eq!(inline.resource_version, 1);
    let parsed: Checkpoint = serde_json::from_value(
        inline
            .checkpoint
            .clone()
            .expect("inline checkpoint document"),
    )
    .expect("valid checkpoint");
    assert_eq!(parsed.summary.goal, "summary through 95");
    assert_eq!(parsed.covered_through, covered);
    let messages: Vec<&str> = issued.history.iter().map(|(m, _)| m.as_str()).collect();
    // The probe was admitted and the others were seeded, so its number comes from
    // another counter and falls on either side of the watermark.
    let probed: i64 = sqlx::query_scalar(
        "SELECT sequence FROM loops.done_turns \
         WHERE fleet_id = $1 AND request_json->>'message' = 'probe'",
    )
    .bind(chat.fleet())
    .fetch_one(&mut *connection)
    .await
    .expect("sequence of the probe");
    let mut uncovered = vec!["turn-96", "turn-97", "turn-98", "turn-99", "turn-100"];
    if probed > seq_95 {
        uncovered.push("probe");
    }
    assert_eq!(messages, uncovered);
    chat.answer(&chat.runner, &issued, "ok", chat.fixtures.after(SLICE * 3))
        .await;

    // A mismatched model digest falls back past `covered_through` to the full history window.
    checkpoint.identity.model = "0".repeat(64);
    sqlx::query("UPDATE loops.compactions SET document = $2 WHERE thread_id = $1")
        .bind(chat.fleet())
        .bind(sqlx::types::Json(&checkpoint))
        .execute(&mut *connection)
        .await
        .expect("mismatch compaction model");
    let fallback_at = chat.fixtures.after(ASKED_LATER * 2);
    chat.ask(TurnKind::Chat, "fallback", fallback_at).await;
    let fallback = chat.run(&chat.runner, chat.fixtures.after(SLICE * 4)).await;
    assert!(
        fallback.history.len() > messages.len() + 1,
        "mismatched compaction must fall back past covered_through, got {} turns",
        fallback.history.len()
    );
    chat.fixtures.cleanup().await;
}
