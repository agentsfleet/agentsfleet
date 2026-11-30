//! A writer pin the daemon's clock found live is judged again by the database's
//! clock once the workspace's storage lock is held.

use std::time::Duration;

use af_core::error_code;
use afd_fleet::durable_task::DurableTaskLifecycle as _;
use sqlx::Connection as _;

use super::{
    super::{
        super::fixture::{Case, exercise, id},
        checkpoint::storage,
        fixture::Decisions,
    },
    api_only, connection, directory, incremental, page, planned, refused, write,
};

// Value: protects=a commit whose writer pin lapsed while it queued for the
// workspace's storage lock publishes nothing, because the supersede that ran
// meanwhile judged that pin by the same database clock; fails_when=the pin is
// judged only by the daemon's clock, so a lapsed pin accepts uploads a
// supersede has already deleted; why_new=the second judgement of the pin had no
// case; seam=the production task verbs over live Postgres, a sibling
// transaction holding the workspace's storage lock past the pin's expiry.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_commit_whose_pin_lapsed_while_it_queued_for_the_storage_lock_publishes_nothing() {
    exercise(queued).await;
}

async fn queued(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    api_only(case, &task).await;
    let tasks = storage(&fixture);
    let plan = planned(&tasks, case, incremental(case, &task, 1)).await;
    let written = write(
        &tasks,
        case,
        &task,
        &plan,
        page(0, vec![directory("a")], vec![]),
    )
    .await;
    let shortened = sqlx::query(
        "UPDATE runner.checkpoint_pins SET expires_at = now() + interval '800 milliseconds' WHERE id = $1",
    )
    .bind(id(&plan.pin.id))
    .execute(&mut *connection(case).await)
    .await
    .expect("the pin has under a second left");
    assert_eq!(shortened.rows_affected(), 1);

    let mut holder = connection(case).await;
    let mut sibling = holder.begin().await.expect("the sibling's transaction");
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *sibling)
        .await
        .expect("the sibling's backend");
    sqlx::query_scalar::<_, af_core::id::Uuid7>(
        "SELECT id FROM identity.lock_workspace_storage($1)",
    )
    .bind(&case.scope.workspace_id)
    .fetch_one(&mut *sibling)
    .await
    .expect("the sibling holds the storage lock");
    let checkpoint = id(&plan.checkpoint_id);
    let input = super::manifest::commit(case, &task, &plan, &[written]);
    let commit = tasks.commit_checkpoint(case.run(), &checkpoint, &input);
    let release = async {
        let mut observer = connection(case).await;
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
        assert!(waited, "the commit never waited for the storage lock");
        // Past the pin's 800 ms, and under the API login's two-second lock wait
        // (`afd_db::login`), which cancels a statement queued longer.
        tokio::time::sleep(Duration::from_millis(1_200)).await;
        sibling
            .commit()
            .await
            .expect("the sibling releases the lock");
    };
    let (committed, ()) = tokio::join!(commit, release);

    refused(
        committed,
        error_code::DURABLE_TASK_STALE_STATE,
        "the pin lapsed by the database's clock while the commit queued",
    );
    let ready: bool =
        sqlx::query_scalar("SELECT ready_at IS NOT NULL FROM runner.checkpoints WHERE id = $1")
            .bind(id(&plan.checkpoint_id))
            .fetch_one(&mut *connection(case).await)
            .await
            .expect("the capture row");
    assert!(!ready, "nothing was published");
    fixture.model.finish().await.expect("fixture cleanup");
}
