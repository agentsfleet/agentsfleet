//! Approval generation/sibling scoping and cross-lane lock ordering races.

use af_core::id::Uuid7;
use af_wire::durable_task::DurableTaskState;
use afd_approval::{Decision, Inbox, Resolution};
use afd_db::test_util::mint_id;
use afd_fleet::durable_task::DurableTaskLifecycle as _;
use afd_turns::{Budgets, Producer, Turns};

use super::super::{
    decisions::stop_reports::report_turns_for,
    fixture::{Case, exercise},
    race_edges::wait_for_blocked_waiter,
    task_tools::started,
};
use super::steer_support::{
    answered_receipt_input, assert_thread_unlocked_nowait, bind_task_run_with_idle_chat_lane,
    seed_queued_question_answer, seed_steered_chat_item, set_task_status_at_generation,
    steer_input,
};
use super::support::{
    commit_tx, continuation_row, hold_thread_lock, raise_secret_card, report_waiting, resolve_card,
    start_and_bind_task_turn, task_state,
};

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
        set_task_status_at_generation(case, &task_id, DurableTaskState::Blocked, 4).await;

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

// Value: protects=resolving a generation-1 approval card after an operator
// paused the task at generation 2 keeps the task `paused` and leaves
// `loops.threads.ready_at` unset; fails_when=`admit_one.sql`'s `ready_lane`
// omits `et.status IN ($21, $22)`; seam=`Inbox::resolve` -> `admit_one.sql`
// over Postgres.
#[tokio::test]
async fn paused_task_approval_resolution_leaves_task_paused_and_lane_unarmed() {
    exercise(async |case| {
        let task_id = start_and_bind_task_turn(case, "paused-card-guard").await;
        let action = raise_secret_card(case, "jira").await;
        set_task_status_at_generation(case, &task_id, DurableTaskState::Paused, 2).await;

        let _cont = resolve_card(case, action.as_str(), Decision::Approved, "human:late", "").await;
        assert_eq!(
            task_state(case, &task_id).await,
            (DurableTaskState::Paused.as_str().into(), 2, false)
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
        let auto_cont = resolve_card(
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
        // The authority change survives retirement of the superseded wake.
        assert_access_decision(case, &auto_action, &auto_cont, "approved", true).await;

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
        assert_access_decision(case, &human_action, &human_cont, "approved", false).await;
        assert_eq!(
            task_state(case, &task_id).await,
            (DurableTaskState::Ready.as_str().into(), 2, true)
        );
    })
    .await;
}

async fn assert_access_decision(
    case: &Case,
    action: &Uuid7,
    answer: &Uuid7,
    status: &str,
    retired: bool,
) {
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    let observed: (String, bool, String, bool) = sqlx::query_as(
        "SELECT g.status, EXISTS(
             SELECT 1 FROM fleet.access_restrictions ar
              WHERE ar.fleet_id = g.fleet_id AND ar.resource_namespace = g.resource_namespace
                AND ar.resource_name = g.resource_name
         ), a.request_json->>'message', a.retired
         FROM fleet.approvals g JOIN (
            SELECT fleet_id, producer_key, resumes_turn_id, request_json, false AS retired
              FROM loops.active_turns WHERE id = $3
            UNION ALL
            SELECT fleet_id, producer_key, resumes_turn_id, request_json, true
              FROM loops.done_turns WHERE id = $3
         ) a ON a.fleet_id = g.fleet_id AND a.producer_key = g.action_id::text
            AND a.resumes_turn_id = g.turn_id
         WHERE g.fleet_id = $1 AND g.action_id = $2 AND g.resolved_at IS NOT NULL",
    )
    .bind(&case.scope.fleet_id)
    .bind(action)
    .bind(answer)
    .fetch_one(&mut *db)
    .await
    .expect("the decision keeps its original answer and resource");
    assert_eq!(
        observed,
        (
            status.to_owned(),
            status == "denied",
            status.to_owned(),
            retired
        )
    );
}

// Value: protects=a waiting answer cannot consume the final slot that would
// unlock its own task, fails_when=the queue counts an unclaimable sibling,
// seam=Inbox::resolve and Turns::backlog over a private Postgres database.
#[tokio::test]
async fn a_held_access_answer_leaves_capacity_for_the_last_sibling() {
    exercise(async |case| {
        let task = start_and_bind_task_turn(case, "held-access-answer").await;
        let first = raise_secret_card(case, "github").await;
        let last = raise_secret_card(case, "linear").await;
        report_waiting(case, "Review access requests.").await;
        let before = case.turns.backlog().await.expect("initial backlog").rows;
        let held = resolve_card(case, first.as_str(), Decision::Denied, "human:1", "").await;
        assert_eq!(
            case.turns.backlog().await.expect("held backlog").rows,
            before
        );
        assert_eq!(
            task_state(case, &task).await,
            (DurableTaskState::Blocked.as_str().into(), 2, false)
        );

        // A new process samples the durable backlog before the final answer.
        let database = case.held.fixtures.database.clone();
        let bus = case.held.fixtures.bus().clone();
        let turns = Turns::for_tests(database.clone(), bus.clone()).with_budgets(Budgets {
            deployment_backlog: before + 1,
        });
        let scope = Some(case.scope.fleet_id.as_str());
        let result = Inbox::new(database, bus, turns)
            .resolve(last.as_str(), Decision::Approved, "human:2", "", scope)
            .await
            .expect("the remaining slot is usable");
        let Resolution::Resolved(winner) = result else {
            unreachable!("the final answer wins, got {result:?}");
        };
        let resumed = winner.continuation_turn_id.expect("last answer");
        assert_access_decision(case, &first, &held, "denied", false).await;
        assert_access_decision(case, &last, &resumed, "approved", false).await;
        assert_eq!(
            case.turns.backlog().await.expect("ready backlog").rows,
            before + 2
        );
        assert_eq!(
            task_state(case, &task).await,
            (DurableTaskState::Ready.as_str().into(), 2, true)
        );
    })
    .await;
}

// Value: protects=a blocked task with two open approvals on the same asking
// turn remains `blocked` with `ready_at` unset when the first card resolves,
// and wakes to `ready` once the second card resolves; fails_when=
// `admit_one.sql` omits the sibling open-approval guard in `ready_lane`/
// `woken_task`; seam=`RunService::report` (Waiting) -> two `Inbox::resolve`
// calls over Postgres.
#[tokio::test]
async fn blocked_task_with_two_open_approvals_waits_for_both_before_waking() {
    exercise(async |case| {
        let task_id = start_and_bind_task_turn(case, "two-open-cards").await;
        let first = raise_secret_card(case, "github").await;
        let second = raise_secret_card(case, "linear").await;
        report_waiting(case, "Approve GitHub and Linear?").await;
        assert_eq!(
            task_state(case, &task_id).await,
            (DurableTaskState::Blocked.as_str().into(), 2, false)
        );

        let _first_cont =
            resolve_card(case, first.as_str(), Decision::Approved, "human:1", "").await;
        assert_eq!(
            task_state(case, &task_id).await,
            (DurableTaskState::Blocked.as_str().into(), 2, false)
        );

        let _second_cont =
            resolve_card(case, second.as_str(), Decision::Approved, "human:2", "").await;
        assert_eq!(
            task_state(case, &task_id).await,
            (DurableTaskState::Ready.as_str().into(), 2, true)
        );
    })
    .await;
}

// Value: protects=`advance_question_answer.sql` never advances a queued
// `QuestionAnswer` continuation belonging to an earlier generation or a
// different asking turn when the active turn reports `Outcome::Waiting`;
// fails_when=`advance_question_answer.sql` omits `durable_task_generation = $6`
// or `resumes_turn_id = $7`; seam=`RunService::report` (Waiting) over Postgres.
#[tokio::test]
async fn waiting_report_ignores_other_turn_or_stale_generation_question_answer() {
    exercise(async |case| {
        let task_id = start_and_bind_task_turn(case, "unscoped-qa-guard").await;
        let wrong_turn = mint_id();
        let _wrong_turn_qa = seed_queued_question_answer(case, &task_id, 1, &wrong_turn).await;
        let _wrong_gen_qa =
            seed_queued_question_answer(case, &task_id, 9, &case.held.turn_id).await;
        report_waiting(case, "Proceed with migration?").await;

        assert_eq!(
            task_state(case, &task_id).await,
            (DurableTaskState::Blocked.as_str().into(), 2, false)
        );
        assert_eq!(report_turns_for(case, &task_id).await.len(), 1);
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
        let task_id = started(case).await;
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
// scope locks in ascending `loops.threads.id` order BEFORE locking the task
// thread, preventing AB-BA deadlocks when `update_turn_result.sql` updates an
// idle chat lane; fails_when=`guard::scope` is removed and `guard::run` locks
// `loops.threads(task_id)` before blocking on `loops.threads(fleet_id)`,
// causing `NOWAIT` on `task_id` to fail with `55P03`; seam=
// `DurableTasks::accept_input` vs chat lane lock over Postgres.
#[tokio::test]
async fn input_receipt_answered_acquires_fleet_scope_before_task_thread_lock() {
    exercise(async |case| {
        let task_id = started(case).await;
        assert!(case.scope.fleet_id < task_id, "task id follows fleet id");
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
            assert_thread_unlocked_nowait(&mut blocker, &task_id).await;
            commit_tx(&mut blocker).await;
        };
        let (res, ()) = tokio::join!(receipt_fut, release);
        let _ = res.expect("answered receipt must serialize cleanly");
    })
    .await;
}
