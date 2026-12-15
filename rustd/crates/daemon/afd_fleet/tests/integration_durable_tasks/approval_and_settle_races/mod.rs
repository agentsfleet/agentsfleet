//! Durable-task settlement and approval-continuation lane routing races.
//!
//! 1. An interpreted chat turn archived into `loops.done_turns` by `input_receipt`
//!    while its owning chat run is still active must not prevent `commit_report`
//!    from settling the run and releasing `loops.threads`.
//! 2. Approval and question continuations raised by a durable-task turn must land
//!    on the task lane with `durable_task_id` / `durable_task_generation` intact
//!    and keep or wake the task `ready` — whether resolved before, after, or
//!    concurrently with the waiting run's report commit.

mod scoping_and_locks;
mod steer_support;
mod support;

use af_wire::durable_task::{DurableTaskInputMode, DurableTaskState};
use afd_approval::{Decision, Inbox, Resolution};
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTaskRun};
use afd_fleet::run::Committed;
use afd_turns::Producer;

use super::{
    decisions::stop_reports::report_turns_for,
    fixture::{GOALS, exercise},
    race_edges::wait_for_blocked_waiter,
    task_tools::{statement, task_start, valid},
};
use steer_support::{answered_receipt_input, seed_steered_chat_item};
use support::{
    approval_action_for_held_turn, archive_interpreted_chat_turn, archived_turn_answer,
    chat_settlement_state, commit_succeeded_chat_report, continuation_row, hold_thread_lock,
    raise_secret_card, release_task_blocked_gen_two, report_waiting, resolve_card,
    start_and_bind_task_turn, task_state,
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

// Value: protects=a concurrent task run calling `accept_input(Answered)` never
// overwrites or archives a chat turn owned by an active chat run in
// `loops.runs`; fails_when=`input_receipt::answer::finish` archives the live
// chat turn with canned text and discards the chat model's grounded reply;
async fn insert_active_task_run(
    db: &mut sqlx::PgConnection,
    task_run_id: &af_core::id::Uuid7,
    task_id: &af_core::id::Uuid7,
    task_turn: &af_core::id::Uuid7,
    task_fence: i64,
    chat_run_id: &af_core::id::Uuid7,
) {
    let sql = "INSERT INTO loops.runs (id, workspace_id, tenant_id, fleet_id, thread_id, \
        turn_id, turn_created_at, posture, provider, model, last_metered_at, runner_id, \
        active_connection_id, fencing_token, status, durable_task_id, durable_task_generation, \
        durable_task_stop_generation, run_expires_at, created_at, updated_at) \
        SELECT $1, workspace_id, tenant_id, fleet_id, $2, $3, turn_created_at, posture, provider, \
        model, last_metered_at, runner_id, active_connection_id, $4, 'active', $2, 1, 0, \
        run_expires_at, now(), now() FROM loops.runs WHERE id = $5";
    sqlx::query(sql)
        .bind(task_run_id)
        .bind(task_id)
        .bind(task_turn)
        .bind(task_fence)
        .bind(chat_run_id)
        .execute(&mut *db)
        .await
        .expect("insert concurrent active task run");
}

async fn seed_concurrent_active_task_run(
    case: &crate::integration_durable_tasks::fixture::Case,
    task_id: &af_core::id::Uuid7,
) -> (af_core::id::Uuid7, i64) {
    let (task_run_id, task_fence) = (afd_db::test_util::mint_id(), 99_i64);
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    let task_turn: af_core::id::Uuid7 =
        sqlx::query_scalar("SELECT id FROM loops.active_turns WHERE durable_task_id = $1 LIMIT 1")
            .bind(task_id)
            .fetch_one(&mut *db)
            .await
            .expect("task turn");
    insert_active_task_run(
        &mut db,
        &task_run_id,
        task_id,
        &task_turn,
        task_fence,
        &case.held.run_key,
    )
    .await;
    let upsert_thread = "INSERT INTO loops.threads (id, workspace_id, fleet_id, tenant_id, \
        thread_type, status, fencing_token, active_run_id, last_runner_id, active_connection_id, \
        run_expires_at, created_at, updated_at) \
        SELECT $1, workspace_id, fleet_id, tenant_id, 'durable_task', 'running', $4, $2, \
        runner_id, active_connection_id, now() + interval '5 minutes', now(), now() \
        FROM loops.runs WHERE id = $3 ON CONFLICT (id) DO UPDATE SET status = 'running', \
        fencing_token = EXCLUDED.fencing_token, active_run_id = EXCLUDED.active_run_id, \
        last_runner_id = EXCLUDED.last_runner_id, active_connection_id = EXCLUDED.active_connection_id, \
        run_expires_at = EXCLUDED.run_expires_at";
    sqlx::query(upsert_thread)
        .bind(task_id)
        .bind(&task_run_id)
        .bind(&case.held.run_key)
        .bind(task_fence)
        .execute(&mut *db)
        .await
        .expect("bind task lane to concurrent run");
    sqlx::query("UPDATE fleet.tasks SET status = 'running' WHERE id = $1")
        .bind(task_id)
        .execute(&mut *db)
        .await
        .expect("mark task running");
    (task_run_id, task_fence)
}

async fn start_task_on_separate_turn(
    case: &crate::integration_durable_tasks::fixture::Case,
) -> af_core::id::Uuid7 {
    let init_turn = case
        .source(
            Producer::Steer,
            &afd_turns::view::steer_actor("task_init_owner"),
        )
        .await;
    case.assign(&init_turn).await;
    let op = afd_db::test_util::mint_id();
    let input = task_start(
        case,
        &init_turn,
        &op,
        GOALS[0],
        GOALS[0],
        vec![statement("fixed")],
    );
    let id = case
        .tasks
        .interpret(case.run(), &valid(input))
        .await
        .expect("start task on separate turn")
        .items
        .first()
        .expect("started item")
        .durable_task_id
        .clone()
        .expect("task id");
    af_core::id::Uuid7::parse(&id).expect("task uuid")
}

// seam=`DurableTasks::accept_input` racing an active chat run over Postgres.
#[tokio::test]
async fn input_receipt_answered_does_not_overwrite_active_chat_run_reply() {
    let capture = af_core::test_util::trace::Capture::install();
    exercise(async |case| {
        let task_id = start_task_on_separate_turn(case).await;
        let item_id = seed_steered_chat_item(case, &task_id, &case.held.turn_id).await;
        let (task_run_id, task_fence) = seed_concurrent_active_task_run(case, &task_id).await;

        let mut receipt = answered_receipt_input(case, &task_id, &case.held.turn_id, &item_id);
        let task_run = DurableTaskRun {
            run_id: &task_run_id,
            runner_id: &case.held.runner,
            fencing_token: u64::try_from(task_fence).expect("positive fence"),
        };
        let mut raw = receipt.into_inner();
        raw.fencing_token = task_run.fencing_token;
        receipt = garde::Unvalidated::new(raw)
            .validate()
            .expect("valid task-run receipt");

        let accepted = case
            .tasks
            .accept_input(task_run, &receipt)
            .await
            .expect("task accepts input receipt");
        assert_eq!(accepted.mode, DurableTaskInputMode::Answered);
        assert!(
            capture
                .events()
                .iter()
                .any(|e| e.field("event") == Some("input_receipt_source_skipped")),
            "must reach lock_unowned_source and skip the active-run-owned chat turn"
        );

        // Active chat turn MUST still be live in `loops.active_turns`, not overwritten.
        let mut db = case.held.fixtures.database.acquire().await.expect("db");
        let still_active: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM loops.active_turns WHERE id = $1)")
                .bind(&case.held.turn_id)
                .fetch_one(&mut *db)
                .await
                .expect("active check");
        drop(db);
        assert!(
            still_active,
            "active chat turn must remain live for its own chat run to answer"
        );

        let grounded_reply = "Passed your focus instruction to the active task.";
        let committed = commit_succeeded_chat_report(case, grounded_reply).await;
        assert!(matches!(committed, Committed::Settled { .. }));
        assert_eq!(
            archived_turn_answer(case).await,
            ("processed".to_owned(), Some(grounded_reply.to_owned()))
        );
    })
    .await;
}
