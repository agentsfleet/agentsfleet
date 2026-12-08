//! A replacement runner reuses a dead runner's effect receipt: the claim is
//! keyed by the turn and the call, so the replacement asking the call the
//! dead runner landed reads its answer, and the timer exists once.

use super::{Checked, Custody, model::Model, seed, worker::Worker};
use crate::schedules::{KOLKATA, WEEKLY};
use afr_tools::catalog::{FILE_WRITE, SCHEDULE};
use agentsfleetd::supervisor::Supervisor;
use serde_json::json;

// Value: protects=a runner killed after its effect landed and replaced
// repeats no effect; fails_when=the claim is keyed by run, so the
// replacement's identical call arms a second timer; why_new=claims
// were keyed by (run, call number); seam=two real runner processes, the
// daemon, live Postgres and the CI R2 bucket.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_replacement_runner_reuses_the_receipt_and_repeats_no_effect() -> Checked {
    let custody = Custody::from_env()?;
    let mut supervisor = Supervisor::new();
    let scene = crate::e2e_clock::scenario_with(&mut supervisor, &custody.knobs()).await;
    custody.seed(&scene).await?;
    let mut model = Model::start().await?;
    let (_replacement, token) = seed::configure(&scene, &model.base()).await?;
    let weekly = json!({"cron_expression": WEEKLY, "timezone": KOLKATA, "prompt": "weekly check"});
    let mut first = Worker::start(&scene, &scene.token, &model)?;
    // A written file makes the workspace one a save holds.
    let note = json!({"path": "notes/effect.md", "content": "before the schedule\n"});
    first
        .next(&mut model)
        .await?
        .call(FILE_WRITE.name(), &note)?;
    first
        .next(&mut model)
        .await?
        .call(SCHEDULE.name(), &weekly)?;
    let landed = first.next(&mut model).await?;
    assert_eq!(
        timers_armed(&scene).await,
        1,
        "the first runner's call landed"
    );
    let _first_log = first.kill().await?;

    let mut second = Worker::start(&scene, &token, &model)?;
    second
        .next(&mut model)
        .await?
        .call(SCHEDULE.name(), &weekly)?;
    let answered = second.next(&mut model).await?;
    assert_eq!(
        timers_armed(&scene).await,
        1,
        "the replacement's call read the receipt and armed nothing"
    );
    answered.answer("scheduled once")?;
    drop(landed);
    let _second_log = second.stop().await?;
    model.finish().await?;
    supervisor.shutdown().await;
    scene.cleanup().await;
    Ok(())
}

/// The fleet's armed timers: what one `schedule` call creates.
async fn timers_armed(scene: &crate::e2e::Scenario) -> i64 {
    let mut connection = scene.booted.database.acquire().await.expect("db conn");
    sqlx::query_scalar(
        "SELECT count(*) FROM thread.timers \
          WHERE fleet_id = $1 AND cancelled_at IS NULL AND fired_at IS NULL",
    )
    .bind(&scene.fleet)
    .fetch_one(&mut *connection)
    .await
    .expect("timer count query succeeds")
}
