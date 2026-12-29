//! Per-task fence rows: isolation between chat and task rows, memory per run,
//! and foreign task rejection (`M265_001` §4 Dimensions 4.1 through 4.3).

mod concurrency;

use std::borrow::Cow;
use std::time::Duration;

use af_core::{error_code, id::Uuid7};
use af_wire::report::{Outcome, ReportCheckpoint, ReportRequest, ReportTelemetry};
use afd_fleet::{
    durable_task::DurableTaskLifecycle as _,
    run::{Acquired, Billed, Issued, Runs, sql::queue},
};
use afd_turns::Producer;
use jiff::Timestamp;

use super::fixture::{Case, exercise};
use crate::seed::{MODEL, PROVIDER, select_fleet};

pub(super) type ThreadSnapshot = (i64, jiff_sqlx::Timestamp, Option<jiff_sqlx::Timestamp>);

async fn conn(case: &Case) -> sqlx::pool::PoolConnection<sqlx::Postgres> {
    case.held
        .fixtures
        .database
        .acquire()
        .await
        .expect("connection")
}

pub(super) async fn thread_row(case: &Case, id: &Uuid7) -> Option<ThreadSnapshot> {
    sqlx::query_as(
        "SELECT s.fencing_token, s.run_expires_at, p.expires_at \
         FROM loops.threads s \
         LEFT JOIN runner.parks p ON p.thread_id = s.id \
         WHERE s.id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *conn(case).await)
    .await
    .expect("read thread row")
}

pub(super) async fn raise_worker_capacity(case: &Case, workers: i32) {
    sqlx::query("UPDATE runner.runners SET worker_count = $2 WHERE id = $1")
        .bind(&case.held.runner)
        .bind(workers)
        .execute(&mut *conn(case).await)
        .await
        .expect("update worker_count");
}

/// Assigns `runner` the fleet's next turn through `runs`, and starts its run.
pub(super) async fn assign_and_issue(
    case: &Case,
    runs: &Runs,
    runner: &Uuid7,
) -> (Acquired, Issued) {
    let acquired = assign(case, runs, runner).await;
    let issued = issue(case, runs, runner, &acquired).await;
    (acquired, issued)
}

pub(super) async fn assign(case: &Case, runs: &Runs, runner: &Uuid7) -> Acquired {
    select_fleet(runs, runner, &case.held.fleet)
        .await
        .expect("a queue head is assigned")
}

pub(super) async fn issue(case: &Case, runs: &Runs, runner: &Uuid7, acquired: &Acquired) -> Issued {
    runs.issue(
        runner,
        acquired,
        Billed {
            tenant_id: &case.held.tenant,
            posture: afd_billing::sql::posture::PLATFORM,
            provider: PROVIDER,
            model: MODEL,
        },
        af_core::clock::now(),
    )
    .await
    .expect("issue answers")
    .expect("run is issued")
}

pub(super) async fn bind_tasks(case: &Case, count: usize) -> Vec<Uuid7> {
    let bound = case
        .tasks
        .bind(case.run(), &case.plan("per-task-rows", count))
        .await
        .expect("bind tasks");
    bound
        .items
        .into_iter()
        .map(|item| item.durable_task_id.expect("each goal starts a task"))
        .collect()
}

pub(super) fn plain_report<'a>(
    run_id: &'a str,
    turn_id: &'a str,
    fence: u64,
    parked_until: Option<Timestamp>,
) -> ReportRequest<'a> {
    ReportRequest {
        effort_fallback: None,
        artifacts: Vec::new(),
        run_id: Cow::Borrowed(run_id),
        turn_id: Cow::Borrowed(turn_id),
        fencing_token: fence,
        outcome: Outcome::Processed,
        durable_task: None,
        failure_reason: None,
        failure_detail: Cow::Borrowed(""),
        response_text: Cow::Borrowed("done"),
        tokens: 0,
        requests: af_wire::usage::RequestLines::default(),
        telemetry: ReportTelemetry {
            time_to_first_token_ms: 0,
            wall_ms: 50,
            segments: None,
        },
        checkpoint: ReportCheckpoint {
            last_turn_id: Cow::Borrowed(turn_id),
        },
        tool_calls: None,
        parked_until,
        folded_through_sequence: None,
        memory: Vec::new(),
        share_overlay: None,
    }
}

/// Dimension 4.1: a fleet row and a task row at the same fencing token move
/// independently under renew, report, and release.
#[tokio::test]
async fn test_integration_two_rows_of_one_fleet_move_apart() {
    exercise(async |case| {
        raise_worker_capacity(case, 4).await;
        let [task_id] = bind_tasks(case, 1).await.try_into().expect("one task");
        let (task_acquired, task_issued) = assign_and_issue(case, &case.held.runs, &case.held.runner).await;
        assert_eq!(task_acquired.durable_task_id.as_ref(), Some(&task_id));
        assert_eq!(task_acquired.fence, case.held.fence);

        let chat_park = af_core::clock::after(af_core::clock::now(), Duration::from_mins(5));
        sqlx::query(
            "INSERT INTO runner.parks (thread_id, runner_id, expires_at, created_at, updated_at) \
             VALUES ($1, $2, $3, now(), now()) \
             ON CONFLICT (thread_id) DO UPDATE \
             SET runner_id = EXCLUDED.runner_id, expires_at = EXCLUDED.expires_at, updated_at = now()",
        )
        .bind(&case.held.fleet)
        .bind(&case.held.runner)
        .bind(jiff_sqlx::ToSqlx::to_sqlx(chat_park))
        .execute(&mut *conn(case).await)
        .await
        .expect("seed chat park");
        let chat_before = thread_row(case, &case.held.fleet).await.expect("chat row");
        let task_before = thread_row(case, &task_id).await.expect("task row");

        let recorded = case
            .held
            .fixtures
            .plane()
            .record_usage_report(
                &case.held.runner,
                &task_issued.run_id,
                task_acquired.fence.as_u64(),
                &[],
                af_core::clock::after(af_core::clock::now(), Duration::from_secs(2)),
            )
            .await
            .expect("task run records usage");
        assert_eq!(recorded, None);
        assert_eq!(
            thread_row(case, &task_id).await.expect("task row"),
            task_before
        );
        assert_eq!(
            thread_row(case, &case.held.fleet).await.expect("chat row"),
            chat_before
        );

        let mut clock = af_observability::verb_span::VerbClock::untimed();
        let req = plain_report(
            task_issued.run_id.as_str(),
            task_acquired.turn_id.as_str(),
            task_acquired.fence.as_u64(),
            None,
        );
        case.held
            .fixtures
            .plane()
            .report_with(
                &case.held.runner,
                &req,
                af_core::clock::after(af_core::clock::now(), Duration::from_secs(3)),
                None,
                &mut clock,
            )
            .await
            .expect("task report commits");
        assert_eq!(
            thread_row(case, &case.held.fleet).await.expect("chat row"),
            chat_before
        );
        let task_after = thread_row(case, &task_id).await.expect("task row");
        assert!(task_after.1.to_jiff() < chat_before.1.to_jiff());
        assert_eq!(task_after.2, None);

        let chat_req = plain_report(
            case.held.issued.run_id.as_str(),
            case.held.turn_id.as_str(),
            case.held.fence.as_u64(),
            Some(chat_park),
        );
        case.held
            .fixtures
            .plane()
            .report_with(
                &case.held.runner,
                &chat_req,
                af_core::clock::after(af_core::clock::now(), Duration::from_secs(4)),
                None,
                &mut clock,
            )
            .await
            .expect("chat report commits");
        assert_eq!(
            thread_row(case, &task_id).await.expect("task row"),
            task_after
        );
    })
    .await;
}

/// Dimension 4.2: a chat run and a task run live on one fleet and one runner
/// each load memory by run id; superseding one refuses only that run with UZ-RUN-005.
#[tokio::test]
async fn test_integration_memory_proves_the_calling_runs_fence() {
    exercise(async |case| {
        raise_worker_capacity(case, 4).await;
        let [task_id] = bind_tasks(case, 1).await.try_into().expect("one task");
        let (_task_acquired, task_issued) =
            assign_and_issue(case, &case.held.runs, &case.held.runner).await;
        let plane = case.held.fixtures.plane();

        plane
            .load(&case.held.runner, &case.held.issued.run_id)
            .await
            .expect("chat run loads memory");
        plane
            .load(&case.held.runner, &task_issued.run_id)
            .await
            .expect("task run loads memory concurrently on the same fleet and runner");

        sqlx::query("UPDATE loops.threads SET fencing_token = fencing_token + 1 WHERE id = $1")
            .bind(&task_id)
            .execute(&mut *conn(case).await)
            .await
            .expect("bump task fence");
        let refused = plane
            .load(&case.held.runner, &task_issued.run_id)
            .await
            .expect_err("superseded task run is refused");
        assert_eq!(refused.code(), error_code::RUN_STALE_FENCING_TOKEN);
        assert_eq!(refused.code().as_str(), "UZ-RUN-005");
        plane
            .load(&case.held.runner, &case.held.issued.run_id)
            .await
            .expect("chat run on its own row still loads memory");
    })
    .await;
}

/// Dimension 4.3: a task row is written only for its fleet's own task; a turn
/// naming another fleet's task is refused by `fk_turns_durable_task_id_scope`.
#[tokio::test]
async fn test_integration_a_task_row_is_written_only_for_the_fleets_task() {
    exercise(async |case| {
        raise_worker_capacity(case, 4).await;
        let [task_id] = bind_tasks(case, 1).await.try_into().expect("one task");
        let (task_acquired, _issued) = assign_and_issue(case, &case.held.runs, &case.held.runner).await;
        assert_eq!(task_acquired.durable_task_id.as_ref(), Some(&task_id));

        let fleet_of_row: Uuid7 =
            sqlx::query_scalar("SELECT fleet_id FROM loops.threads WHERE id = $1")
                .bind(&task_id)
                .fetch_one(&mut *conn(case).await)
                .await
                .expect("task row exists");
        assert_eq!(fleet_of_row, case.scope.fleet_id);

        let other = case.sibling().await;
        let err = sqlx::query(
            "INSERT INTO loops.active_turns \
                (id, thread_id, fleet_id, workspace_id, sequence, producer, producer_key, payload_digest, actor, kind, \
                 status, request_json, durable_task_id, durable_task_generation, created_at, updated_at) \
             VALUES ($1, $2, $2, $3, 99, 'durable_task_continuation', $4, 'digest', 'task:test', 'continuation', \
                     'received', '{}'::jsonb, $5, 1, now(), now())",
        )
        .bind(afd_db::test_util::mint_id())
        .bind(&other.scope.fleet_id)
        .bind(&other.scope.workspace_id)
        .bind(afd_db::test_util::mint_id().as_str())
        .bind(&task_id)
        .execute(&mut *conn(&other).await)
        .await
        .expect_err("foreign task turn must violate fk_active_turns_durable_task_id_scope");
        assert!(err.to_string().contains("fk_active_turns_durable_task_id_scope"), "{err}");

        let bogus = afd_db::test_util::mint_id();
        let row: Option<(Uuid7,)> = sqlx::query_as(queue::ASSIGN_HEAD)
            .bind(&other.scope.fleet_id)
            .bind(&other.held.runner)
            .bind(Duration::from_secs(38))
            .bind(Duration::from_secs(114))
            .bind(afd_state::sql::RUNNER_STATUS_ACTIVE)
            .bind(afd_state::sql::RUN_STATUS_ACTIVE)
            .bind(afd_state::sql::RUN_STATUS_EXPIRED)
            .bind(af_wire::durable_task::CAPABILITY)
            .bind(af_wire::durable_task::DurableTaskState::Ready.as_str())
            .bind(af_wire::durable_task::DurableTaskState::Running.as_str())
            .bind(afd_state::sql::FLEET_STATUS_ACTIVE)
            .bind(af_core::turn::status::RECEIVED)
            .bind(false)
            .bind(Producer::QuestionAnswer.as_str())
            .bind(Some(&bogus))
            .bind(afd_billing::nanos::MS_PER_SEC)
            .bind(afd_billing::RUN_NANOS_PER_SEC)
            .bind(af_wire::usage::LineKind::Runtime.as_str())
            .bind(i64::from(u32::MAX))
            .bind(afd_db::test_util::mint_id())
            .bind(None::<&Uuid7>)
            .bind(af_core::lane::lane_type::CHAT)
            .bind(af_core::lane::lane_type::TASK)
            .bind(af_core::lane::status::RUNNING)
            .bind(Producer::SlackMention.as_str())
            .bind(afd_app::Provider::Slack.id())
            .bind(afd_app::slack::PERSON_ACTOR_PATTERN)
            .bind(afd_app::slack::PERSON_ACTOR_SEPARATOR)
            .fetch_optional(&mut *conn(&other).await)
            .await
            .expect("query succeeds");
        assert!(row.is_none());
        assert!(thread_row(&other, &bogus).await.is_none());
        other.held.fixtures.cleanup().await;
    })
    .await;
}
