//! Durable-task settlement and approval-continuation lane routing races.
//!
//! 1. An interpreted chat turn archived into `loops.done_turns` by `input_receipt`
//!    while its owning chat run is still active must not prevent `commit_report`
//!    from settling the run and releasing `loops.threads`.
//! 2. Approval and question continuations raised by a durable-task turn must land
//!    on the task lane with `durable_task_id` / `durable_task_generation` intact
//!    and keep or wake the task `ready` — whether resolved before or after the
//!    waiting run commits its report.

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_wire::{
    durable_task::{
        DecisionDurableTaskVersion, DurableTaskInputMode, DurableTaskInputReceiptInput,
        DurableTaskState,
    },
    report::Outcome,
};
use afd_approval::{Decision, GrantKind, Inbox, IntegrationGrants, Requested, Resolution, Wanted};
use afd_fleet::{
    durable_task::DurableTaskLifecycle as _,
    run::{Committed, Terminal, Verdict},
};
use afd_turns::Producer;

use super::{
    decisions::stop_reports::{report_turns_for, run_report, start_one_task},
    fixture::{Case, exercise},
    report_settlement::request,
};

// Value: protects=a chat run whose source turn was already archived by
// `input_receipt::answer::finish` still commits its report and releases
// `loops.threads`; fails_when=`commit_report.sql` rejects the archived
// interpreted turn, leaving `loops.runs` active and the chat lane wedged;
// seam=`DurableTasks::accept_input` -> `Runs::commit_report` over Postgres.
#[tokio::test]
async fn chat_run_releases_thread_when_input_receipt_already_archived_interpreted_turn() {
    exercise(async |case| {
        let bound = case
            .tasks
            .bind(case.run(), &case.plan("wedge-race", 1))
            .await
            .expect("bind one task from live chat run");
        let item = bound.items.first().expect("one bound item");
        let task_id = item.durable_task_id.clone().expect("task id");

        let mut db = case.held.fixtures.database.acquire().await.expect("db");
        sqlx::query("UPDATE loops.active_turns SET interpreted_at = now() WHERE id = $1")
            .bind(&case.held.turn_id)
            .execute(&mut *db)
            .await
            .expect("mark source turn interpreted");
        drop(db);

        let input = garde::Unvalidated::new(DurableTaskInputReceiptInput {
            fencing_token: case.held.fence.as_u64(),
            durable_task: Some(DecisionDurableTaskVersion {
                durable_task_id: task_id.to_string(),
                generation: 1,
            }),
            item_id: item.item_id.to_string(),
            source_turn_id: case.held.turn_id.to_string(),
            operation_id: afd_db::test_util::mint_id().to_string(),
            mode: DurableTaskInputMode::Answered,
            response_text: Some("Task answered the interpreted turn.".to_owned()),
        })
        .validate()
        .expect("valid input receipt");
        case.tasks
            .accept_input(case.run(), &input)
            .await
            .expect("input receipt settles source turn while chat run is live");

        let committed = commit_succeeded_chat_report(case, "Chat run finished.").await;
        assert!(
            matches!(committed, Committed::Settled { .. }),
            "already-archived interpreted turn must still settle chat run, got {committed:?}"
        );

        let mut db = case.held.fixtures.database.acquire().await.expect("db");
        let run_status: String = sqlx::query_scalar("SELECT status FROM loops.runs WHERE id = $1")
            .bind(&case.held.run_key)
            .fetch_one(&mut *db)
            .await
            .expect("read settled run status");
        assert_eq!(run_status, "reported");

        let lane: (Option<Uuid7>, Option<Uuid7>, String) = sqlx::query_as(
            "SELECT active_run_id, active_connection_id, status FROM loops.threads WHERE id = $1",
        )
        .bind(&case.scope.fleet_id)
        .fetch_one(&mut *db)
        .await
        .expect("read released chat lane");
        assert_eq!(lane, (None, None, "idle".to_owned()));

        let archived: (String, Option<String>) =
            sqlx::query_as("SELECT status, answer_text FROM loops.done_turns WHERE id = $1")
                .bind(&case.held.turn_id)
                .fetch_one(&mut *db)
                .await
                .expect("done_turns preserves task answer");
        assert_eq!(archived.0, "processed");
        assert_eq!(
            archived.1.as_deref(),
            Some("Task answered the interpreted turn.")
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
        let mut waiting = request(case, None);
        waiting.outcome = Outcome::Waiting;
        waiting.response_text = Cow::Borrowed("Approve deploying branch fix?");
        run_report(case, &case.tasks, &waiting).await;

        let (status, generation, _) = task_state(case, &task_id).await;
        assert_eq!(status, DurableTaskState::Blocked.as_str());
        assert_eq!(generation, 2);

        let mut db = case.held.fixtures.database.acquire().await.expect("db");
        let action_id: Uuid7 = sqlx::query_scalar(
            "SELECT action_id FROM fleet.approvals WHERE fleet_id = $1 AND turn_id = $2",
        )
        .bind(&case.scope.fleet_id)
        .bind(&case.held.turn_id)
        .fetch_one(&mut *db)
        .await
        .expect("question card on task turn");
        drop(db);

        let continuation_id = resolve_card(
            case,
            action_id.as_str(),
            Decision::Answered,
            "human:reviewer",
            "Yes, deploy it.",
        )
        .await;

        let mut db = case.held.fixtures.database.acquire().await.expect("db");
        let row: (Uuid7, Option<Uuid7>, Option<i64>, Option<Uuid7>) = sqlx::query_as(
            "SELECT thread_id, durable_task_id, durable_task_generation, resumes_turn_id \
             FROM loops.active_turns WHERE id = $1",
        )
        .bind(&continuation_id)
        .fetch_one(&mut *db)
        .await
        .expect("read admitted continuation turn");
        drop(db);
        assert_eq!(row.0, task_id, "continuation must target task lane");
        assert_eq!(row.1, Some(task_id.clone()));
        assert_eq!(row.2, Some(2));
        assert_eq!(row.3, Some(case.held.turn_id.clone()));

        let (woken_status, _, ready_set) = task_state(case, &task_id).await;
        assert_eq!(woken_status, DurableTaskState::Ready.as_str());
        assert!(ready_set, "task lane must be marked ready");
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
        let grants = IntegrationGrants::new(case.held.fixtures.database.clone(), Entropy::new());
        let raised = grants
            .request(
                &case.scope.workspace_id,
                &case.scope.fleet_id,
                Wanted {
                    name: "sentry",
                    kind: GrantKind::Secret,
                    scope: None,
                    turn: &case.held.turn_id,
                    call: None,
                    connection_consent: false,
                },
                case.held.now,
            )
            .await
            .expect("raise grant card on task turn");
        let Requested::Raised { action, .. } = raised else {
            unreachable!("expected Raised, got {raised:?}");
        };

        let continuation_id = resolve_card(
            case,
            action.as_str(),
            Decision::Approved,
            "connection:sentry",
            "",
        )
        .await;

        let mut waiting = request(case, None);
        waiting.outcome = Outcome::Waiting;
        waiting.response_text = Cow::Borrowed("");
        run_report(case, &case.tasks, &waiting).await;

        let (status, generation, ready_set) = task_state(case, &task_id).await;
        assert_eq!(status, DurableTaskState::Ready.as_str());
        assert_eq!(generation, 2);
        assert!(ready_set, "task lane must be ready for next run");

        let mut db = case.held.fixtures.database.acquire().await.expect("db");
        let row: (Uuid7, Option<Uuid7>, Option<i64>, String) = sqlx::query_as(
            "SELECT thread_id, durable_task_id, durable_task_generation, producer \
             FROM loops.active_turns WHERE id = $1",
        )
        .bind(&continuation_id)
        .fetch_one(&mut *db)
        .await
        .expect("read advanced continuation turn");
        drop(db);
        assert_eq!(row.0, task_id);
        assert_eq!(row.1, Some(task_id.clone()));
        assert_eq!(row.2, Some(2));
        assert_eq!(row.3, Producer::QuestionAnswer.as_str());
        assert!(
            report_turns_for(case, &task_id).await.is_empty(),
            "already-answered approval emits no stopped-for-question report"
        );
    })
    .await;
}

async fn commit_succeeded_chat_report(case: &Case, reply: &str) -> Committed {
    let reported = case
        .held
        .runs
        .load_for_report(&case.held.run_key, &case.held.runner)
        .await
        .expect("load active chat run")
        .expect("chat run still active");
    let pricing = case.held.fixtures.pricing(&case.held.run_key).await;
    let now = case.held.fixtures.metered_since(&case.scope.fleet_id).await;
    let mut report = crate::report_commit::report(
        &case.held.run_key,
        &case.held.runner,
        &reported,
        (&case.held.run_key, &pricing),
        reply,
        now,
    );
    report.outcome = Terminal {
        verdict: Verdict::Succeeded,
        ..report.outcome
    };
    case.held
        .runs
        .commit_report(report)
        .await
        .expect("chat report commits cleanly")
}

async fn resolve_card(
    case: &Case,
    action_id: &str,
    decision: Decision,
    actor: &str,
    text: &str,
) -> Uuid7 {
    let inbox = Inbox::new(
        case.held.fixtures.database.clone(),
        case.held.fixtures.bus().clone(),
        case.turns.clone(),
    );
    let resolution = inbox
        .resolve(
            action_id,
            decision,
            actor,
            text,
            Some(case.scope.fleet_id.as_str()),
        )
        .await
        .expect("resolve card");
    let Resolution::Resolved(resolved) = resolution else {
        unreachable!("expected Resolved, got {resolution:?}");
    };
    resolved
        .continuation_turn_id
        .expect("continuation turn admitted")
}

async fn task_state(case: &Case, task_id: &Uuid7) -> (String, i64, bool) {
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    let (status, generation): (String, i64) =
        sqlx::query_as("SELECT status, generation FROM fleet.tasks WHERE id = $1")
            .bind(task_id)
            .fetch_one(&mut *db)
            .await
            .expect("read task state");
    let ready_set: bool =
        sqlx::query_scalar("SELECT ready_at IS NOT NULL FROM loops.threads WHERE id = $1")
            .bind(task_id)
            .fetch_one(&mut *db)
            .await
            .expect("read task lane readiness");
    (status, generation, ready_set)
}

/// Starts one task and binds `case.held`'s live turn onto the task lane as
/// production issuance does.
async fn start_and_bind_task_turn(case: &Case, tag: &str) -> Uuid7 {
    let task_id = start_one_task(case, tag).await;
    case.attach(&task_id).await;
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    sqlx::query("DELETE FROM loops.active_turns WHERE durable_task_id = $1 AND id <> $2")
        .bind(&task_id)
        .bind(&case.held.turn_id)
        .execute(&mut *db)
        .await
        .expect("clear synthetic initial continuation");
    sqlx::query(
        "UPDATE loops.active_turns \
         SET thread_id = $1, durable_task_id = $1, durable_task_generation = 1 \
         WHERE id = $2",
    )
    .bind(&task_id)
    .bind(&case.held.turn_id)
    .execute(&mut *db)
    .await
    .expect("bind held turn onto task lane");
    task_id
}
