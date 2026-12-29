//! Folded single-query parity and multi-page history continuation proofs.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use af_context::Checkpoint;
use af_wire::memory::{MemoryDelta, Visibility};
use af_wire::turn::TurnKind;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{self, Ran, Window};
use afd_fleet::run::history::Conversations;

use super::super::chat::{ASKED_LATER, Chat, FOLLOW_UP, Issued};
use super::{
    matching_checkpoint_json, seed_done_turn_with_call, seed_share_overlay, with_fleet_run,
};
use crate::report_seed::SLICE;
use crate::support::Fixtures;

fn assert_folded_all_branches(answer: &serde_json::Value) {
    with_fleet_run(answer, |run| {
        let comp = run.compaction.expect("compaction delivered");
        assert_eq!(comp.resource_version, 1);
        let parsed: Checkpoint = serde_json::from_value(comp.checkpoint.expect("checkpoint json"))
            .expect("valid checkpoint");
        assert_eq!(parsed.summary.goal, "folded compaction summary");

        let hist: Vec<(&str, Vec<&str>)> = run
            .history
            .iter()
            .map(|t| {
                (
                    t.message.as_ref(),
                    t.calls.iter().map(|c| c.tool.as_ref()).collect(),
                )
            })
            .collect();
        assert_eq!(
            hist,
            vec![
                ("after-3", vec!["tool-after-3"]),
                ("after-4", vec!["tool-after-4"]),
            ],
            "only post-watermark turns with their exact tool calls should load"
        );

        let mem = run.memory.expect("memory window");
        assert_eq!(
            mem.memory.first().map(|m| m.key.as_ref()),
            Some("folded-key")
        );
        let overlay = run.share_overlays.first().expect("share overlay delivered");
        assert_eq!(overlay.child_lane_id.as_ref(), "child-1");
        assert_eq!(overlay.branch.as_ref(), "agentsfleet/subagent/child-1");
    });
}

async fn seed_probe_and_memory(chat: &Chat) -> Issued {
    chat.ask(TurnKind::Chat, "probe", chat.fixtures.enrolled_at())
        .await;
    let probe = chat.run(&chat.runner, chat.fixtures.enrolled_at()).await;
    chat.answer_remembering(
        &chat.runner,
        &probe,
        "probed",
        vec![MemoryDelta {
            key: Cow::Borrowed("folded-key"),
            content: Cow::Borrowed("folded-value"),
            category: Cow::Borrowed("core"),
            visibility: Visibility::Fleet,
        }],
        chat.fixtures.after(SLICE),
    )
    .await;
    probe
}

async fn seed_compacted_history(chat: &Chat, probe: &Issued) {
    let mut seq2 = 0_i64;
    for (idx, label) in ["before-1", "before-2", "after-3", "after-4"]
        .into_iter()
        .enumerate()
    {
        let offset = Duration::from_secs(20 + u64::try_from(idx).expect("small idx"));
        let (_, seq) = seed_done_turn_with_call(
            chat,
            label,
            &format!("ans-{}", idx + 1),
            &format!("tool-{label}"),
            chat.fixtures.after(offset),
        )
        .await;
        if idx == 1 {
            seq2 = seq;
        }
    }

    let doc = matching_checkpoint_json(chat, probe, u64::try_from(seq2).expect("pos"));
    let saved_at = jiff_sqlx::Timestamp::from(chat.fixtures.after(Duration::from_secs(25)));
    sqlx::query(
        "INSERT INTO loops.compactions \
         (thread_id, resource_version, document, created_at, updated_at) \
         VALUES ($1, 1, $2, $3, $3)",
    )
    .bind(&chat.fleet)
    .bind(&doc)
    .bind(saved_at)
    .execute(&mut *chat.fixtures.database.acquire().await.expect("conn"))
    .await
    .expect("seed compaction");
}

fn assert_single_folded_query(ran: &Ran) {
    let folded_calls: u64 = ran
        .statements()
        .iter()
        .filter(|(sql, _)| {
            sql.contains("loops.compactions")
                && sql.contains("loops.done_turns")
                && sql.contains("loops.items")
                && sql.contains("memory.window")
                && sql.contains("share_overlay")
        })
        .map(|(_, calls)| *calls)
        .sum();
    assert_eq!(folded_calls, 1, "{:?}", ran.statements());
}

/// A follow-up chat turn with matching compaction, post-watermark history + tool calls,
/// own + shared memory, and a pending `share` overlay executes **1 folded SQL statement**
/// and delivers exact parity across every field.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_assignment_context_folds_compaction_history_calls_memory_and_overlays() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let chat = Chat::open_in(fixtures).await;

    let probe = seed_probe_and_memory(&chat).await;
    seed_compacted_history(&chat, &probe).await;

    let next_id = chat
        .ask(TurnKind::Chat, FOLLOW_UP, chat.fixtures.after(ASKED_LATER))
        .await;
    seed_share_overlay(&chat, "child-1", "agentsfleet/subagent/child-1").await;

    let assigned = chat.assign(&chat.runner).await.expect("assign follow-up");
    assert_eq!(assigned.turn_id, next_id);

    let plane = chat.fixtures.plane();
    let window = Window::open(&owner).await;
    let answer = plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 2))
        .await
        .expect("issue")
        .expect("assigned");
    let ran = window.close().await;

    assert_folded_all_branches(&answer);
    assert_single_folded_query(&ran);

    owner.close().await;
    chat.fixtures.cleanup().await;
}

fn assert_multipage_history(answer: &serde_json::Value) {
    with_fleet_run(answer, |run| {
        let got: Vec<(&str, Vec<&str>)> = run
            .history
            .iter()
            .map(|t| {
                (
                    t.message.as_ref(),
                    t.calls.iter().map(|c| c.tool.as_ref()).collect(),
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                ("page-turn-1", vec!["page-tool-1"]),
                ("page-turn-2", vec!["page-tool-2"]),
                ("page-turn-3", vec!["page-tool-3"]),
                ("page-turn-4", vec!["page-tool-4"]),
                ("page-turn-5", vec!["page-tool-5"]),
            ]
        );
    });
}

/// When Page 1 fills `page_turns` and stays under `MESSAGE_BYTES_MAX`, `finish_first_page_on`
/// seamlessly walks Page 2+ and preserves exact oldest-first turn and tool-call order.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_assignment_context_continues_multipage_history_from_folded_page_one() {
    let fixtures = Fixtures::create_isolated().await;
    let chat = Chat::open_in(fixtures).await;

    for idx in 1_u64..=5 {
        let _ = seed_done_turn_with_call(
            &chat,
            &format!("page-turn-{idx}"),
            &format!("page-ans-{idx}"),
            &format!("page-tool-{idx}"),
            chat.fixtures.after(Duration::from_secs(idx)),
        )
        .await;
    }

    chat.ask(TurnKind::Chat, FOLLOW_UP, chat.fixtures.after(ASKED_LATER))
        .await;
    let assigned = chat.assign(&chat.runner).await.expect("assign");
    let mut plane = chat.fixtures.plane();
    plane.thread = Arc::new(Conversations::new(chat.fixtures.database.clone()).with_page_turns(2));

    let answer = plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE))
        .await
        .expect("issue")
        .expect("assigned");
    assert_multipage_history(&answer);

    chat.fixtures.cleanup().await;
}
