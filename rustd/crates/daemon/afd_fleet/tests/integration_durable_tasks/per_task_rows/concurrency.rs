//! Concurrent chat alongside a live task run, and two concurrent task runs of
//! one fleet (`M265_001` §4 Dimensions 4.4 and 4.5).

use af_core::{id::Uuid7, test_util::trace::Capture};
use af_wire::turn::{SteerDisposition, TurnKind};
use afd_turns::{IncomingTurn, Key, Producer, Reply, view::steer_actor};

use super::super::fixture::exercise;
use super::{assign_and_issue, bind_tasks, plain_report, raise_worker_capacity, thread_row};

/// Dimension 4.4: while a task run is live on its own row, a person's steer
/// answers `started` and assigns a chat run on the fleet's chat row without
/// touching the task's generation or `used_runs`.
#[tokio::test]
async fn integration_a_chat_turn_is_assigned_while_a_task_run_is_live() {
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

        let (task_acquired, _task_issued) = assign_and_issue(case, &case.held.runner).await;
        assert_eq!(task_acquired.durable_task_id.as_ref(), Some(&task_id));
        let task_stats_before: (i64, i32) =
            sqlx::query_as("SELECT generation, used_runs FROM fleet.durable_tasks WHERE id = $1")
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

        let (chat_acquired, chat_issued) = assign_and_issue(case, &case.held.runner).await;
        assert_eq!(chat_acquired.durable_task_id, None);
        assert_eq!(chat_acquired.turn_id, admitted.stored.id);
        assert_eq!(chat_issued.task, None);

        let task_stats_after: (i64, i32) =
            sqlx::query_as("SELECT generation, used_runs FROM fleet.durable_tasks WHERE id = $1")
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
async fn integration_two_tasks_of_one_fleet_run_at_once() {
    exercise(async |case| {
        raise_worker_capacity(case, 4).await;
        let tasks = bind_tasks(case, 2).await;
        assert_eq!(tasks.len(), 2);

        let capture = Capture::install();
        let (first, second) = tokio::join!(
            assign_and_issue(case, &case.held.runner),
            assign_and_issue(case, &case.held.runner),
        );
        let assigned_tasks: std::collections::BTreeSet<Uuid7> = [
            first.0.durable_task_id.clone().expect("first is a task"),
            second.0.durable_task_id.clone().expect("second is a task"),
        ]
        .into_iter()
        .collect();
        let expected: std::collections::BTreeSet<Uuid7> = tasks.iter().cloned().collect();
        assert_eq!(assigned_tasks, expected, "both tasks run concurrently");

        for task_id in &tasks {
            assert!(
                thread_row(case, task_id).await.is_some(),
                "each task holds its own row in thread.threads"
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
