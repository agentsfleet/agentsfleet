//! A delayed subagent receipt is not a pending answer to a human decision.

use afd_fleet::durable_task::DurableTaskLifecycle as _;
use afd_turns::Producer;

use super::{
    Case, Uuid7, continuations, exercise, later_message, parked, started, state, task_input, valid,
};

// Value: protects=human steering after a child reply; fails_when=the reply
// hides the need for a continuation; why_new=normal blocked fixtures have an
// empty queue; seam=task_input preparation and locked acceptance.
#[tokio::test]
async fn a_late_child_receipt_does_not_hide_a_human_steer() {
    exercise(async |case| {
        let task = started(case).await;
        parked(
            case,
            &task,
            "UPDATE fleet.tasks SET status = 'blocked' WHERE id = $1",
        )
        .await;
        let (items, _) = state(case, &task).await;
        let note = queue_late_reply(case, &task).await;
        let person = afd_turns::view::steer_actor("native_durable_task_owner");
        let source = later_message(case, Producer::Steer, &person).await;
        let input = task_input(case, &source, task.as_str(), "Repair it");
        case.tasks
            .interpret(case.run(), &valid(input))
            .await
            .expect("steer");
        assert_eq!(state(case, &task).await, (items + 1, "ready".to_owned()));
        assert_eq!(continuations(case, &task).await, 1);
        let archived_status: Option<String> = sqlx::query_scalar(
            "SELECT status FROM loops.done_turns WHERE id = $1 AND thread_id = $2",
        )
        .bind(note)
        .bind(task)
        .fetch_optional(
            &mut *case
                .held
                .fixtures
                .database
                .acquire()
                .await
                .expect("history"),
        )
        .await
        .expect("archived receipt");
        assert_eq!(
            archived_status.as_deref(),
            Some(af_core::turn::status::CANCELLED),
            "retired continuation must never stay stuck as received"
        );
    })
    .await;
}

async fn queue_late_reply(case: &Case, task: &Uuid7) -> Uuid7 {
    let note = afd_db::test_util::mint_id();
    let mut db = case.held.fixtures.database.acquire().await.expect("queue");
    sqlx::query(
        "INSERT INTO loops.active_turns
                (id, thread_id, fleet_id, workspace_id, kind, actor, status, producer,
                 payload_digest, request_json, created_at, updated_at, durable_task_id, durable_task_generation)
             SELECT $1, id, fleet_id, workspace_id, 'subagent_msg', $2, 'received', $3,
                    encode(sha256(convert_to('{}'::jsonb::text, 'UTF8')), 'hex'),
                    '{}'::jsonb, now(), now(), id, generation FROM fleet.tasks WHERE id = $4",
    )
    .bind(&note)
    .bind(format!("subagent:{}", afd_db::test_util::mint_id()))
    .bind(Producer::SubagentMessage.as_str())
    .bind(task)
    .execute(&mut *db)
    .await
    .expect("late receipt");
    note
}
