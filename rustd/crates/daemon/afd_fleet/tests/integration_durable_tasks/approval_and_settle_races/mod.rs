//! Durable-task settlement and approval-continuation lane routing races.
//!
//! 1. An interpreted chat turn archived into `loops.done_turns` by `input_receipt`
//!    while its owning chat run is still active must not prevent `commit_report`
//!    from settling the run and releasing `loops.threads`.
//! 2. Approval and question continuations raised by a durable-task turn must land
//!    on the task lane with `durable_task_id` / `durable_task_generation` intact
//!    and keep or wake the task `ready` — whether resolved before, after, or
//!    concurrently with the waiting run's report commit.

mod support;

use af_wire::durable_task::DurableTaskState;
use afd_approval::{Decision, Inbox, Resolution};
use afd_fleet::durable_task::DurableTaskLifecycle as _;
use afd_fleet::run::Committed;
use afd_turns::Producer;

use super::{
    decisions::stop_reports::report_turns_for, fixture::exercise,
    race_edges::wait_for_blocked_waiter,
};
use support::{
    answered_receipt_input, approval_action_for_held_turn, archive_interpreted_chat_turn,
    archived_turn_answer, bind_task_run_with_idle_chat_lane, chat_settlement_state,
    commit_succeeded_chat_report, commit_tx, continuation_row, hold_thread_lock, raise_secret_card,
    release_task_blocked_gen_two, report_waiting, resolve_card, seed_steered_chat_item,
    set_task_blocked_at_generation, start_and_bind_task_turn, steer_input, task_state,
};

// Value: protects=a chat run whose source turn was already archived by
// `input_receipt::answer::finish` still commits its report and releases
// `loops.threads`; fails_when=`commit_report.sql` rejects the archived
// interpreted turn, leaving `loops.runs` active and the chat lane wedged;
// seam=`DurableTasks::accept_input` -> `Runs::commit_report` over Postgres.
#[tokio::test]
async fn chat_run_releases_thread_when_input_receipt_already_archived_interpreted_turn() {
    exercise(async |case| {
        let answer = "Task answered the interpreted turn.";
        archive_interpreted_chat_turn(case, answer).await;
        let committed = commit_succeeded_chat_report(case, "Chat run finished.").await;
        assert!(
            matches!(committed, Committed::Settled { .. }),
            "archived interpreted turn must settle chat run, got {committed:?}"
        );
        assert_eq!(
            chat_settlement_state(case).await,
            ("reported".into(), None, None, "idle".into())
        );
        assert_eq!(
            archived_turn_answer(case).await,
            ("processed".to_owned(), Some(answer.to_owned()))
        );
    })
    .await;
}

// Value: protects=answering a question/approval raised by a durable task routes
// the continuation onto the task lane with the task's current generation and
// wakes the blocked task back to `ready`; fails_when=the continuation lands on
// the chat lane with `durable_task_id = NULL` or leaves `fleet.tasks` blocked;
// seam=`RunService::report` (Waiting) -> `Inbox::resolve` over Postgres.
#[tokio::test]
async fn durable_task_human_approval_resumes_task_lane_and_wakes_blocked_task() {
    exercise(async |case| {
        let task_id = start_and_bind_task_turn(case, "human-approval-lane").await;
        report_waiting(case, "Approve deploying branch fix?").await;
        assert_eq!(
            task_state(case, &task_id).await,
            (DurableTaskState::Blocked.as_str().into(), 2, false)
        );
        let action_id = approval_action_for_held_turn(case).await;
        let cont = resolve_card(
            case,
            action_id.as_str(),
            Decision::Answered,
            "human:rev",
            "Yes.",
        )
        .await;
        let (thread_id, dt_id, generation, resumes, _) = continuation_row(case, &cont).await;
        assert_eq!(
            (thread_id, dt_id, generation, resumes),
            (
                task_id.clone(),
                Some(task_id.clone()),
                Some(2),
                Some(case.held.turn_id.clone()),
            )
        );
        assert_eq!(
            task_state(case, &task_id).await,
            (DurableTaskState::Ready.as_str().into(), 2, true)
        );
    })
    .await;
}

// Value: protects=a task approval resolved before the waiting run commits its
// report (e.g. connection consent) keeps the task `ready` at its next
// generation and advances the queued `QuestionAnswer` continuation rather than
// stranding the task `blocked`; fails_when=`settle_missing` blocks the task or
// leaves the continuation at a stale generation; seam=`Inbox::resolve` ->
// `RunService::report` (Waiting) over Postgres.
#[tokio::test]
async fn durable_task_connection_consent_before_waiting_report_keeps_task_ready() {
    exercise(async |case| {
        let task_id = start_and_bind_task_turn(case, "consent-before-wait").await;
        let action = raise_secret_card(case, "sentry").await;
        let cont = resolve_card(
            case,
            action.as_str(),
            Decision::Approved,
            "connection:sentry",
            "",
        )
        .await;
        report_waiting(case, "").await;

        assert_eq!(
            task_state(case, &task_id).await,
            (DurableTaskState::Ready.as_str().into(), 2, true)
        );
        let (thread_id, dt_id, generation, _, producer) = continuation_row(case, &cont).await;
        assert_eq!(
            (thread_id, dt_id, generation),
            (task_id.clone(), Some(task_id.clone()), Some(2))
        );
        assert_eq!(producer, Producer::QuestionAnswer.as_str());
        assert_eq!(report_turns_for(case, &task_id).await, Vec::new());
    })
    .await;
}

// Value: protects=concurrent `Inbox::resolve` overlapping a task lane lock and
// generation bump never writes a stale `durable_task_generation` onto the
// continuation turn; fails_when=`admit_one.sql` reads `fleet.tasks.generation`
// unlocked before locking `loops.threads`, stranding the task `ready` at gen 2
// with a gen 1 turn; seam=`Inbox::resolve` racing `loops.threads`/`fleet.tasks`
// update over Postgres.
#[tokio::test]
async fn concurrent_resolve_during_task_transition_writes_matching_generation() {
    exercise(async |case| {
        let task_id = start_and_bind_task_turn(case, "concurrent-gen-bump").await;
        let action = raise_secret_card(case, "linear").await;
        let (mut blocker, pid) = hold_thread_lock(case, &task_id).await;
        let inbox = Inbox::new(
            case.held.fixtures.database.clone(),
            case.held.fixtures.bus().clone(),
            case.turns.clone(),
        );
        let fleet_str = case.scope.fleet_id.as_str().to_owned();
        let resolve_handle = tokio::spawn(async move {
            inbox
                .resolve(
                    action.as_str(),
                    Decision::Approved,
                    "human:race",
                    "",
                    Some(&fleet_str),
                )
                .await
        });
        wait_for_blocked_waiter(&case.held.fixtures.database, pid).await;
        release_task_blocked_gen_two(&mut blocker, &task_id).await;

        let Resolution::Resolved(resolved) = resolve_handle
            .await
            .expect("join resolve")
            .expect("resolve ok")
        else {
            unreachable!("expected Resolved");
        };
        let cont = resolved.continuation_turn_id.expect("continuation id");
        let (thread_id, dt_id, generation, _, _) = continuation_row(case, &cont).await;
        assert_eq!(
            (thread_id, dt_id, generation),
            (task_id.clone(), Some(task_id.clone()), Some(2))
        );
        assert_eq!(
            task_state(case, &task_id).await,
            (DurableTaskState::Ready.as_str().into(), 2, true)
        );
    })
    .await;
}

// Value: protects=answering a stale approval card from an earlier task
// generation after steers/resumes advanced the task never stamps the current
// generation, arms `ready_at`, or wakes a newer blocked wait; fails_when=
// `admit_one.sql` ignores `earlier_turn.durable_task_generation` and hijacks
// the newer wait; seam=`Inbox::resolve` -> `admit_one.sql` over Postgres.
#[tokio::test]
async fn stale_approval_from_earlier_generation_does_not_wake_or_hijack_newer_wait() {
    exercise(async |case| {
        let task_id = start_and_bind_task_turn(case, "stale-card-guard").await;
        let stale_action = raise_secret_card(case, "jira").await;
        set_task_blocked_at_generation(case, &task_id, 4).await;

        let cont = resolve_card(
            case,
            stale_action.as_str(),
            Decision::Approved,
            "human:late",
            "",
        )
        .await;
        let (thread_id, dt_id, generation, _, _) = continuation_row(case, &cont).await;
        assert_eq!(
            (thread_id, dt_id, generation),
            (task_id.clone(), Some(task_id.clone()), Some(1))
        );
        assert_eq!(
            task_state(case, &task_id).await,
            (DurableTaskState::Blocked.as_str().into(), 4, false)
        );
    })
    .await;
}

// Value: protects=when one task turn raises both an auto-approved connection
// consent card and a sibling human approval card, `settle_missing` keeps the
// task `blocked` with a stop report until the human card is also resolved;
// fails_when=`advance_question_answer.sql` advances the auto-approved
// continuation while an open `fleet.approvals` row remains on the same turn;
// seam=`Inbox::resolve` + `RunService::report` (Waiting) over Postgres.
#[tokio::test]
async fn same_turn_mixed_auto_and_open_human_approval_blocks_until_all_resolved() {
    exercise(async |case| {
        let task_id = start_and_bind_task_turn(case, "mixed-parallel-cards").await;
        let auto_action = raise_secret_card(case, "github").await;
        let human_action = raise_secret_card(case, "sentry").await;
        let _auto_cont = resolve_card(
            case,
            auto_action.as_str(),
            Decision::Approved,
            "connection:github",
            "",
        )
        .await;
        report_waiting(case, "Approve Sentry access?").await;

        assert_eq!(
            task_state(case, &task_id).await,
            (DurableTaskState::Blocked.as_str().into(), 2, false)
        );
        assert_eq!(report_turns_for(case, &task_id).await.len(), 1);

        let human_cont = resolve_card(
            case,
            human_action.as_str(),
            Decision::Approved,
            "human:sentry",
            "",
        )
        .await;
        let (_, _, generation, _, _) = continuation_row(case, &human_cont).await;
        assert_eq!(generation, Some(2));
        assert_eq!(
            task_state(case, &task_id).await,
            (DurableTaskState::Ready.as_str().into(), 2, true)
        );
    })
    .await;
}

// Value: protects=`DurableTasks::interpret` locks steered task threads in
// canonical `loops.threads -> fleet.tasks` order so steering never deadlocks
// against concurrent task-lane writers; fails_when=`commit.rs` locks
// `fleet.tasks` without first locking `loops.threads(task_id)`; seam=
// `DurableTasks::interpret` vs `loops.threads` lock over Postgres.
#[tokio::test]
async fn concurrent_steer_serializes_behind_task_thread_lock_without_deadlock() {
    exercise(async |case| {
        let task_id = super::task_tools::started(case).await;
        let person = afd_turns::view::steer_actor("steer_lock_owner");
        let source = case.source(Producer::Steer, &person).await;
        case.assign(&source).await;
        let (mut blocker, pid) = hold_thread_lock(case, &task_id).await;
        let input = steer_input(case, &task_id, &source);
        let steer_fut = case.tasks.interpret(case.run(), &input);
        let release = async {
            wait_for_blocked_waiter(&case.held.fixtures.database, pid).await;
            commit_tx(&mut blocker).await;
        };
        let (res, ()) = tokio::join!(steer_fut, release);
        let out = res.expect("steer succeeds after task thread lock releases");
        assert_eq!(out.items.len(), 1);
    })
    .await;
}

// Value: protects=`DurableTasks::accept_input(Answered)` acquires fleet thread
// scope locks in ascending `loops.threads.id` order before locking the task
// thread, preventing AB-BA deadlocks when `update_turn_result.sql` updates an
// idle chat lane; fails_when=`input_receipt::accept` locks `loops.threads(T)`
// before `loops.threads(F)`; seam=`DurableTasks::accept_input` vs chat lane
// lock over Postgres.
#[tokio::test]
async fn input_receipt_answered_acquires_fleet_scope_before_task_thread_lock() {
    exercise(async |case| {
        let task_id = super::task_tools::started(case).await;
        let person = afd_turns::view::steer_actor("receipt_lock_owner");
        let source = case.source(Producer::Steer, &person).await;
        case.assign(&source).await;
        let item_id = seed_steered_chat_item(case, &task_id, &source).await;
        bind_task_run_with_idle_chat_lane(case, &task_id).await;

        let (mut blocker, pid) = hold_thread_lock(case, &case.scope.fleet_id).await;
        let receipt_input = answered_receipt_input(case, &task_id, &source, &item_id);
        let receipt_fut = case.tasks.accept_input(case.run(), &receipt_input);
        let release = async {
            wait_for_blocked_waiter(&case.held.fixtures.database, pid).await;
            commit_tx(&mut blocker).await;
        };
        let (res, ()) = tokio::join!(receipt_fut, release);
        let _ = res.expect("answered receipt must serialize cleanly");
    })
    .await;
}
