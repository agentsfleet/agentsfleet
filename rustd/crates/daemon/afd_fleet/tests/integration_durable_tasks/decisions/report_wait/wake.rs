//! A finished check on the head a waiting task is armed on wakes it once, and
//! never when the task moved on, or spent its allowance, before the wake took its lock.

use std::time::Duration;

use af_core::test_util::trace::Capture;
use af_wire::durable_task::DurableTaskState;
use afd_fleet::durable_task::{DurableTaskCheck, DurableTaskLifecycle as _, DurableTasks};
use sqlx::Connection as _;

use super::{
    super::{
        super::fixture::{Case, exercise, id},
        fixture::Decisions,
        github_authority, publication_refusal,
    },
    capture, completed,
    support::{Observation, decision, observe},
};
use afd_fleet::test_util::github::Server;

/// What a provider delivery names of a waiting task.
struct Armed {
    head: String,
    repository: u64,
    installation: u64,
}

impl Armed {
    fn check<'a>(&'a self, case: &'a Case, delivery: &'a str) -> DurableTaskCheck<'a> {
        DurableTaskCheck {
            workspace_id: &case.scope.workspace_id,
            installation_id: self.installation,
            repository_id: self.repository,
            head: &self.head,
            delivery,
            check: None,
        }
    }
}

// Value: protects=a delivered check wakes the task armed on its head once, and
// answers nothing woken when the task spent its allowance or moved to another
// generation between the list of waiting tasks and the wake's own lock;
// fails_when=a task out of allowance wakes, a task that moved is woken at a
// generation it no longer holds, or a rolled-back wake leaves the wait cancelled;
// why_new=the wake's refusals under its row lock had no case; seam=
// `DurableTaskLifecycle::wake_on_check` over live Postgres, a task armed by the
// production report, a sibling transaction holding its row.
#[tokio::test]
async fn a_delivered_check_wakes_a_waiting_task_unless_it_moved_or_spent_its_allowance() {
    exercise(async |case| Box::pin(waking(case)).await).await;
}

#[expect(
    clippy::future_not_send,
    reason = "a thread-local trace `Capture` lives across `.await`; one thread polls it"
)]
async fn waking(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let server = Server::start(vec![]).await;
    let tasks = github_authority::tasks(&fixture, &server).await;
    let _target = publication_refusal::prepared(case, task.clone()).await;
    let (checkpoint, _saved) = capture(&fixture, &task).await;
    let semantic = decision(&fixture, task.clone(), &checkpoint).await;
    let durable_task = id(&semantic.durable_task.durable_task_id);
    observe(&server, Observation::Pending);
    observe(&server, Observation::Pending);
    assert_eq!(
        completed(case, &tasks, semantic).await,
        DurableTaskState::Waiting
    );
    let armed = armed(case, &durable_task).await;
    let capture = Capture::install();

    // Out of allowance: the wake refuses and the wait stays armed.
    set(case, &durable_task, "used_runs = max_runs").await;
    assert_eq!(
        tasks
            .wake_on_check(&armed.check(case, "spent"))
            .await
            .expect("a wake"),
        0
    );
    assert_eq!(state(case, &durable_task).await, ("waiting".to_owned(), 0));
    assert_eq!(
        events(&capture, "dt_check_wake_exhausted"),
        1,
        "the spent allowance is said once"
    );
    set(case, &durable_task, "used_runs = 0").await;

    // Moved on while the wake waits for the row: nothing is woken or cancelled.
    let generation = moved_while_waking(case, &tasks, &armed, &durable_task).await;
    let (status, cancelled) = state(case, &durable_task).await;
    assert_eq!((status.as_str(), cancelled), ("waiting", 0));
    assert_eq!(events(&capture, "dt_transition"), 0, "nothing was woken");

    // The delivery then wakes the task once, at the generation it holds now.
    assert_eq!(
        tasks
            .wake_on_check(&armed.check(case, "woken"))
            .await
            .expect("a wake"),
        1
    );
    assert_eq!(state(case, &durable_task).await, ("ready".to_owned(), 1));
    assert_eq!(
        tasks
            .wake_on_check(&armed.check(case, "again"))
            .await
            .expect("a wake"),
        0,
        "a task that is ready is not waiting on anything"
    );
    assert_eq!(events(&capture, "dt_transition"), 1);
    assert_eq!(generation_of(case, &durable_task).await, generation + 1);
    drop(capture);
    server.finish().await;
    fixture.model.finish().await.expect("model cleanup");
}

/// The head the task waits on and the provider identities its target names.
async fn armed(case: &Case, task: &af_core::id::Uuid7) -> Armed {
    let (head, repository, installation): (String, i64, i64) = sqlx::query_as(
        "SELECT wait_expected_head, (target->>'repository_id')::bigint, \
         (target->>'installation_id')::bigint FROM fleet.durable_tasks WHERE id = $1",
    )
    .bind(task)
    .fetch_one(
        &mut *case
            .held
            .fixtures
            .database
            .acquire()
            .await
            .expect("observer"),
    )
    .await
    .expect("the armed wait");
    Armed {
        head,
        repository: u64::try_from(repository).expect("a repository identity"),
        installation: u64::try_from(installation).expect("an installation identity"),
    }
}

/// `assignment` applied to the task's row, whatever else it holds.
async fn set(case: &Case, task: &af_core::id::Uuid7, assignment: &str) {
    let statement = format!("UPDATE fleet.durable_tasks SET {assignment} WHERE id = $1");
    let changed = sqlx::query(sqlx::AssertSqlSafe(statement))
        .bind(task)
        .execute(
            &mut *case
                .held
                .fixtures
                .database
                .acquire()
                .await
                .expect("observer"),
        )
        .await
        .expect("the row is updated");
    assert_eq!(changed.rows_affected(), 1);
}

/// The task's status, and how many of its waits are cancelled.
async fn state(case: &Case, task: &af_core::id::Uuid7) -> (String, i64) {
    sqlx::query_as(
        "SELECT status, count(wait_cancelled_at) FROM fleet.durable_tasks \
         WHERE id = $1 GROUP BY status",
    )
    .bind(task)
    .fetch_one(
        &mut *case
            .held
            .fixtures
            .database
            .acquire()
            .await
            .expect("observer"),
    )
    .await
    .expect("the task's state")
}

async fn generation_of(case: &Case, task: &af_core::id::Uuid7) -> i64 {
    sqlx::query_scalar("SELECT generation FROM fleet.durable_tasks WHERE id = $1")
        .bind(task)
        .fetch_one(
            &mut *case
                .held
                .fixtures
                .database
                .acquire()
                .await
                .expect("observer"),
        )
        .await
        .expect("the task's generation")
}

fn events(capture: &Capture, event: &str) -> usize {
    capture
        .events()
        .iter()
        .filter(|seen| seen.field("event") == Some(event))
        .count()
}

/// A wake that waits on the task's row while a sibling advances its
/// generation, and the generation the sibling left.
async fn moved_while_waking(
    case: &Case,
    tasks: &DurableTasks,
    armed: &Armed,
    task: &af_core::id::Uuid7,
) -> i64 {
    let mut holder = case
        .held
        .fixtures
        .database
        .acquire()
        .await
        .expect("a holder");
    let mut sibling = holder.begin().await.expect("the sibling's transaction");
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *sibling)
        .await
        .expect("the sibling's backend");
    let generation: i64 = sqlx::query_scalar(
        "UPDATE fleet.durable_tasks SET generation = generation + 1 WHERE id = $1 RETURNING generation",
    )
    .bind(task)
    .fetch_one(&mut *sibling)
    .await
    .expect("the sibling advances the generation");
    let delivery = armed.check(case, "moved");
    let woken = tasks.wake_on_check(&delivery);
    let release = async {
        let mut observer = case
            .held
            .fixtures
            .database
            .acquire()
            .await
            .expect("observer");
        let mut waited = false;
        for _ in 0..400 {
            waited = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE $1::int = ANY(pg_blocking_pids(pid)))",
            )
            .bind(pid)
            .fetch_one(&mut *observer)
            .await
            .expect("the activity view");
            if waited {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(waited, "the wake never waited on the held row");
        sibling.commit().await.expect("the sibling commits");
    };
    let (woken, ()) = tokio::join!(woken, release);
    assert_eq!(woken.expect("the wake is answered"), 0, "the task moved on");
    generation
}
