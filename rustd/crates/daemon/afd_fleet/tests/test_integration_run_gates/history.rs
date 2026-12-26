//! A chat run's earlier turns, as the plane hands them to a runner.
//!
//! `test_integration_run_history.rs` proves the read; these drive the path around
//! it: `RunService::assign_selected` issues a run, `RunService::report` ends it, and the
//! next run's payload carries what that report left. They live under this
//! suite because an issued run needs the provider seed only it owns.

use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_wire::turn::TurnKind;
use afd_db::test_util::unreachable_db;
use afd_fleet::run::RunService;
use afd_fleet::run::history::Conversations;

use super::chat::{ASKED_LATER, Chat, FIRST_ANSWER, FIRST_MESSAGE, FOLLOW_UP, first_turn};
use crate::report_seed::SLICE;

/// A chat message held after the fleet answered the one before it carries
/// that message and answer in its run's `history`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_follow_up_run_carries_the_previous_turn() {
    let chat = Chat::open().await;
    chat.first_turn().await;
    let asked = chat
        .ask(TurnKind::Chat, FOLLOW_UP, chat.fixtures.after(ASKED_LATER))
        .await;

    let follow_up = chat.run(&chat.runner, chat.fixtures.after(SLICE * 2)).await;

    assert_eq!(follow_up.turn_id, asked);
    assert_eq!(follow_up.history, first_turn());
    chat.fixtures.cleanup().await;
}

/// Two messages queued at once: the second waits while the first holds the
/// fleet's thread, then runs after the first's report and reads it as a
/// finished turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_second_message_waits_for_the_first_and_carries_it() {
    let chat = Chat::open().await;
    let asked = chat
        .ask(TurnKind::Chat, FIRST_MESSAGE, chat.fixtures.enrolled_at())
        .await;
    let second = chat
        .ask(TurnKind::Chat, FOLLOW_UP, chat.fixtures.after(ASKED_LATER))
        .await;

    let first = chat.run(&chat.runner, chat.fixtures.enrolled_at()).await;
    let waiting = chat.assign(&chat.spare).await;
    chat.answer(
        &chat.runner,
        &first,
        FIRST_ANSWER,
        chat.fixtures.after(SLICE),
    )
    .await;
    let follow_up = chat.run(&chat.spare, chat.fixtures.after(SLICE * 2)).await;

    assert_eq!(first.turn_id, asked);
    assert!(
        first.history.is_empty(),
        "nothing finished before the first"
    );
    assert!(waiting.is_none(), "one fleet, one holder: the second waits");
    assert_eq!(follow_up.turn_id, second);
    assert_eq!(follow_up.history, first_turn());
    chat.fixtures.cleanup().await;
}

/// A webhook held after a finished chat turn carries no history: turns are
/// for chat runs alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_non_chat_run_carries_no_history_through_the_plane() {
    let chat = Chat::open().await;
    chat.first_turn().await;
    let delivered = chat
        .ask(
            TurnKind::Webhook,
            "a push landed",
            chat.fixtures.after(ASKED_LATER),
        )
        .await;

    let webhook = chat.run(&chat.runner, chat.fixtures.after(SLICE * 2)).await;

    assert_eq!(webhook.turn_id, delivered);
    assert!(webhook.history.is_empty(), "{:?}", webhook.history);
    chat.fixtures.cleanup().await;
}

/// A thread that will not answer costs a follow-up its turns, never its
/// run: the plane issues it with no history rather than refusing the poll.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_follow_up_run_is_issued_when_its_thread_will_not_answer() {
    let chat = Chat::open().await;
    chat.first_turn().await;
    let asked = chat
        .ask(TurnKind::Chat, FOLLOW_UP, chat.fixtures.after(ASKED_LATER))
        .await;
    let silent = RunService {
        durable_task_reports: None,
        thread: Arc::new(Conversations::new(unreachable_db())),
        ..chat.fixtures.plane()
    };

    let follow_up = chat
        .run_through(&silent, &chat.runner, chat.fixtures.after(SLICE * 2))
        .await;

    assert_eq!(follow_up.turn_id, asked);
    assert!(follow_up.history.is_empty(), "{:?}", follow_up.history);
    chat.fixtures.cleanup().await;
}

/// A run reads the turns before its own event: a run that finished after
/// the held event was stamped is no turn of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_run_history_stops_at_its_own_event() {
    let chat = Chat::open().await;
    let asked = chat
        .ask(TurnKind::Chat, FIRST_MESSAGE, chat.fixtures.enrolled_at())
        .await;
    chat.finished(FOLLOW_UP, FIRST_ANSWER, chat.fixtures.after(SLICE))
        .await;

    let held = chat.run(&chat.runner, chat.fixtures.after(SLICE * 2)).await;

    assert_eq!(held.turn_id, asked);
    assert!(held.history.is_empty(), "{:?}", held.history);
    chat.fixtures.cleanup().await;
}

/// The issued-run line carries how long its event waited for a runner, on
/// the daemon's own clock: admitted at T, polled at T + 350 ms, logged 350
/// plus the time the poll itself took to write the run.
#[tokio::test]
async fn test_runner_run_issued_logs_queue_wait() {
    const WAITED_MS: i64 = 350;
    const WAITED: Duration = Duration::from_millis(WAITED_MS.unsigned_abs());
    let chat = Chat::open().await;
    chat.ask(TurnKind::Chat, FIRST_MESSAGE, chat.fixtures.enrolled_at())
        .await;

    let log = af_core::test_util::trace::Capture::install();
    let polled = std::time::Instant::now();
    chat.run(&chat.runner, chat.fixtures.after(WAITED)).await;
    let call_ms = i64::try_from(polled.elapsed().as_millis()).expect("a short call");
    let issued = log.only("runner_run_issued");
    drop(log);

    let logged: i64 = issued
        .field("queue_wait_ms")
        .and_then(|millis| millis.parse().ok())
        .expect("a fresh run logs its queue wait");
    assert!(
        (WAITED_MS..=WAITED_MS + call_ms).contains(&logged),
        "{logged} ms outside {WAITED_MS}..={} ms: {:?}",
        WAITED_MS + call_ms,
        issued.fields
    );
    chat.fixtures.cleanup().await;
}

// Value: protects=select_calls_of_turns returns calls in newest-first turn
// order and ascending call order and cuts older turns once prior_bytes hits
// the frame budget; fails_when=SQL ordering or prior_bytes filter breaks;
// why_new=T2 batches calls per page in SQL; seam=Conversations::calls_of_turns.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_calls_of_turns_batches_in_order_and_respects_byte_budget() {
    use afd_fleet::run::history::Thread as _;

    let chat = Chat::open().await;
    let first = chat
        .ask(TurnKind::Chat, "first", chat.fixtures.enrolled_at())
        .await;
    let second = chat
        .ask(TurnKind::Chat, "second", chat.fixtures.after(ASKED_LATER))
        .await;
    let third = chat
        .ask(
            TurnKind::Chat,
            "third",
            chat.fixtures.after(ASKED_LATER * 2),
        )
        .await;

    let mut conn = chat
        .fixtures
        .database
        .acquire()
        .await
        .expect("a pooled connection");
    for (turn_id, fence, seq, output) in [
        (&first, 1_i64, 1_i64, "oldest-output"),
        (&second, 2, 1, "mid-output-1234567890"),
        (&third, 3, 1, "newest-1"),
        (&third, 3, 2, "newest-2"),
    ] {
        sqlx::query(
            "INSERT INTO loops.items \
             (id, thread_id, fleet_id, workspace_id, turn_id, fencing_token, sequence, kind, tool, status, \
              arguments, truncated_arguments, output, output_line_count, truncated, created_at, updated_at) \
             VALUES ($1, $2, $2, $3, $4, $5, $6, 'tool_call', 'shell', 'succeeded', \
                     '{}'::jsonb, false, $7, 1, false, now(), now())",
        )
        .bind(afd_db::test_util::mint_id())
        .bind(&chat.fleet)
        .bind(&chat.workspace)
        .bind(turn_id)
        .bind(fence)
        .bind(seq)
        .bind(output)
        .execute(&mut *conn)
        .await
        .expect("seeded tool call");
    }
    drop(conn);

    let thread = Conversations::new(chat.fixtures.database.clone());
    let ids = vec![third.clone(), second.clone(), first.clone()];
    let all = thread
        .calls_of_turns(&chat.workspace, &chat.fleet, &ids, 1024 * 1024)
        .await
        .expect("full batch reads");
    let ordered: Vec<(Uuid7, i64, &str)> = all
        .iter()
        .map(|row| (row.turn_id.clone(), row.sequence, row.output.as_str()))
        .collect();
    assert_eq!(
        ordered,
        [
            (third.clone(), 1, "newest-1"),
            (third.clone(), 2, "newest-2"),
            (second.clone(), 1, "mid-output-1234567890"),
            (first.clone(), 1, "oldest-output"),
        ]
    );

    // Budget smaller than third + second cuts first (oldest), while keeping
    // the newest turn that fit before the cut plus the turn that crossed it.
    let cut = thread
        .calls_of_turns(&chat.workspace, &chat.fleet, &ids, 40)
        .await
        .expect("budgeted batch reads");
    let cut_turns: Vec<Uuid7> = cut.iter().map(|row| row.turn_id.clone()).collect();
    assert_eq!(cut_turns, [third.clone(), third, second]);
    chat.fixtures.cleanup().await;
}

// Value: protects=fresh chat turns report may_resume_checkpoint=false and
// earlier_runs=0 so issue skips the 12-RT turn_checkpoints.resume probe and
// finished_calls query; fails_when=assign_turn_head drops either column or
// misclassifies fresh turns; why_new=T1+K1 and T6; seam=Runs::select.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_fresh_chat_assignment_sets_skip_flags() {
    let chat = Chat::open().await;
    chat.ask(TurnKind::Chat, FIRST_MESSAGE, chat.fixtures.enrolled_at())
        .await;

    let acquired = chat
        .assign(&chat.runner)
        .await
        .expect("fresh chat turn assigns");
    assert!(
        !acquired.opened.may_resume_checkpoint,
        "a fresh chat turn has no checkpoint head and is not an answer"
    );
    assert_eq!(
        acquired.earlier_runs, 0,
        "a fresh chat turn has no earlier runs"
    );
    chat.fixtures.cleanup().await;
}
