//! Concurrent chat alongside a live task run, and two concurrent task runs of
//! one fleet (`M265_001` §4 Dimensions 4.4 and 4.5).

use std::collections::BTreeSet;
use std::time::Duration;

use af_core::{id::Uuid7, test_util::trace::Capture};
use af_crypto::entropy::Entropy;
use af_wire::turn::{SteerDisposition, TurnKind};
use afd_db::config::DbRole;
use afd_fleet::run::Runs;
use afd_turns::{IncomingTurn, Key, Producer, Reply, view::steer_actor};

use super::super::fixture::exercise;
use super::{
    assign, assign_and_issue, bind_tasks, issue, plain_report, raise_worker_capacity, thread_row,
};

/// Dimension 4.4: while a task run is live on its own row, a person's steer
/// answers `started` and assigns a chat run on the fleet's chat row without
/// touching the task's generation or `used_runs`.
#[tokio::test]
async fn test_integration_a_chat_turn_is_assigned_while_a_task_run_is_live() {
    exercise(async |case| {
        raise_worker_capacity(case, 4).await;
        let [task_id] = bind_tasks(case, 1).await.try_into().expect("one task");
        let mut clock = af_observability::verb_span::VerbClock::untimed();
        let req = plain_report(
            case.held.issued.run_id.as_str(),
            case.held.turn_id.as_str(),
            case.held.fence.as_u64(),
            None,
        );
        case.held
            .fixtures
            .plane()
            .report_with(
                &case.held.runner,
                &req,
                af_core::clock::now(),
                None,
                &mut clock,
            )
            .await
            .expect("initial chat settles");

        let (task_acquired, _task_issued) =
            assign_and_issue(case, &case.held.runs, &case.held.runner).await;
        assert_eq!(task_acquired.durable_task_id.as_ref(), Some(&task_id));
        let task_stats_before: (i64, i32) =
            sqlx::query_as("SELECT generation, used_runs FROM fleet.tasks WHERE id = $1")
                .bind(&task_id)
                .fetch_one(
                    &mut *case
                        .held
                        .fixtures
                        .database
                        .acquire()
                        .await
                        .expect("connection"),
                )
                .await
                .expect("task stats");

        let actor = steer_actor("user_chat_beside_task");
        let admitted = case
            .turns
            .admit(IncomingTurn {
                producer: Producer::Steer,
                key: Key::Repeated(afd_db::test_util::mint_id().as_str()),
                fleet: &case.scope.fleet_id,
                workspace: &case.scope.workspace_id,
                actor: &actor,
                event_type: TurnKind::Chat,
                request_json: r#"{"message":"report status"}"#,
                reply: Reply::None,
                sender_id: None,
            })
            .await
            .expect("admit steer");
        let facts = case
            .turns
            .run_facts(
                &case.scope.fleet_id,
                &admitted.stored.id,
                afd_turns::PersonSteer {
                    machine_actor: afd_turns::view::ACTOR_MACHINE,
                    actor_pattern: "steer:%",
                },
            )
            .await
            .expect("read run_facts");
        let placed = afd_turns::view::disposition::of(&facts, &actor, admitted.stored.id.as_str());
        assert_eq!(placed.disposition, SteerDisposition::Started);
        assert_eq!(placed.folded_into_turn_id, None);

        let (chat_acquired, chat_issued) =
            assign_and_issue(case, &case.held.runs, &case.held.runner).await;
        assert_eq!(chat_acquired.durable_task_id, None);
        assert_eq!(chat_acquired.turn_id, admitted.stored.id);
        assert_eq!(chat_issued.task, None);

        let task_stats_after: (i64, i32) =
            sqlx::query_as("SELECT generation, used_runs FROM fleet.tasks WHERE id = $1")
                .bind(&task_id)
                .fetch_one(
                    &mut *case
                        .held
                        .fixtures
                        .database
                        .acquire()
                        .await
                        .expect("connection"),
                )
                .await
                .expect("task stats after");
        assert_eq!(task_stats_after, task_stats_before);
    })
    .await;
}

/// Dimension 4.5: two ready tasks of one fleet run concurrently across two
/// concurrent assigners, writing two task rows and logging `thread_fence_assigned`
/// twice with `row_kind = "task"`.
#[tokio::test]
async fn test_integration_two_tasks_of_one_fleet_run_at_once() {
    exercise(async |case| {
        raise_worker_capacity(case, 4).await;
        let tasks = bind_tasks(case, 2).await;
        assert_eq!(tasks.len(), 2);

        let capture = Capture::install();
        let (first, second) = tokio::join!(
            assign_and_issue(case, &case.held.runs, &case.held.runner),
            assign_and_issue(case, &case.held.runs, &case.held.runner),
        );
        let assigned_tasks: BTreeSet<Uuid7> = [
            first.0.durable_task_id.clone().expect("first is a task"),
            second.0.durable_task_id.clone().expect("second is a task"),
        ]
        .into_iter()
        .collect();
        let expected: BTreeSet<Uuid7> = tasks.iter().cloned().collect();
        assert_eq!(assigned_tasks, expected, "both tasks run concurrently");

        for task_id in &tasks {
            assert!(
                thread_row(case, task_id).await.is_some(),
                "each task holds its own row in loops.threads"
            );
        }

        let task_events: Vec<_> = capture
            .events()
            .into_iter()
            .filter(|event| {
                event.field("event") == Some("thread_fence_assigned")
                    && event.field("row_kind") == Some("task")
            })
            .collect();
        assert_eq!(
            task_events.len(),
            2,
            "thread_fence_assigned logged twice with row_kind=task: {task_events:?}"
        );
    })
    .await;
}

/// Stops this case's first claim and its first starting run at the clock each
/// reads, until the test opens gate 1 and gate 2: a claim has then seen the
/// ready tasks and locked none, and a starting run holds its runner's row and
/// not yet its task's. The wait lifts the API login's `lock_timeout`, so a slow
/// machine cannot cancel it.
const GATED_CLOCK: &str = "CREATE SCHEMA gated; \
    GRANT USAGE ON SCHEMA gated TO PUBLIC; \
    CREATE FUNCTION gated.clock_timestamp() RETURNS timestamptz LANGUAGE plpgsql AS $$ \
    DECLARE gate bigint := CASE WHEN current_query() LIKE '%claimed_lane%' THEN 1 ELSE 2 END; \
    BEGIN \
      IF pg_try_advisory_xact_lock(10 + gate) THEN \
        PERFORM set_config('lock_timeout', '0', true); \
        PERFORM pg_advisory_xact_lock_shared(gate); \
      END IF; \
      RETURN pg_catalog.clock_timestamp(); \
    END $$; \
    DO $$ BEGIN EXECUTE format('ALTER DATABASE %I SET search_path = gated, pg_catalog, public', \
      current_database()); END $$; \
    SELECT pg_advisory_lock(1), pg_advisory_lock(2)";
const OPEN_GATE_1: &str = "SELECT pg_advisory_unlock(1)";
const OPEN_GATE_2: &str = "SELECT pg_advisory_unlock(2)";
const ONE_WAITS: &str = "SELECT count(*) = 1 FROM pg_stat_activity \
    WHERE datname = current_database() AND wait_event_type = 'Lock'";
const TWO_WAIT: &str = "SELECT count(*) = 2 FROM pg_stat_activity \
    WHERE datname = current_database() AND wait_event_type = 'Lock'";
/// Whether a statement waits for the run that is stopped at gate 2.
const BEHIND_THE_START: &str = "SELECT EXISTS (SELECT 1 FROM pg_locks gate \
    JOIN pg_stat_activity waiter ON gate.pid = ANY(pg_blocking_pids(waiter.pid)) \
    WHERE gate.locktype = 'advisory' AND gate.objid = 2 AND NOT gate.granted)";

/// Asks `question` of the case's database until the answer is yes.
async fn until(observer: &mut sqlx::PgConnection, question: &'static str) {
    while !sqlx::query_scalar::<_, bool>(question)
        .fetch_one(&mut *observer)
        .await
        .expect("read what the database is doing")
    {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// An assignment that saw a task before another assignment took it still locks
/// that task's row as it passes over it, and keeps it locked. The run starting
/// for that task holds the runner's row and waits for the task's, so an
/// assignment that then waited for the runner's would never end.
#[tokio::test]
async fn test_integration_a_task_starts_while_another_is_assigned_to_the_same_runner() {
    exercise(async |case| {
        raise_worker_capacity(case, 4).await;
        let tasks = bind_tasks(case, 2).await;
        let runner = &case.held.runner;
        let owner = case.held.fixtures.open(DbRole::Migrator).await;
        let mut gates = owner.acquire().await.expect("owner connection");
        sqlx::raw_sql(GATED_CLOCK)
            .execute(&mut *gates)
            .await
            .expect("close both gates");
        let stoppable = Runs::new(
            case.held.fixtures.open(DbRole::Api).await,
            case.held.fixtures.bus().clone(),
            Entropy::new(),
        );

        let ((second, _run), first) =
            tokio::join!(assign_and_issue(case, &stoppable, runner), async {
                until(&mut gates, ONE_WAITS).await;
                let first = assign(case, &case.held.fixtures.runs(), runner).await;
                let open = async {
                    until(&mut gates, TWO_WAIT).await;
                    until(&mut gates, OPEN_GATE_1).await;
                    until(&mut gates, BEHIND_THE_START).await;
                    until(&mut gates, OPEN_GATE_2).await;
                };
                tokio::join!(issue(case, &stoppable, runner, &first), open);
                first
            });

        let started: BTreeSet<_> = [first, second]
            .into_iter()
            .filter_map(|acquired| acquired.durable_task_id)
            .collect();
        assert_eq!(started, tasks.into_iter().collect());
    })
    .await;
}
