//! A replacement runner reuses a dead runner's effect receipt: the claim is
//! keyed by the turn and the call, so the replacement asking the call the
//! dead runner landed reads its answer, and the schedule exists once.

use super::{Checked, custody::Custody, model::Model, seed, worker::Worker};
use crate::definition_install::seal;
use crate::schedules::{KOLKATA, WEEKLY, schedules_held};
use crate::verbs::{FakeQStash, QSTASH_TOKEN};
use afr_tools::catalog::{CRON_ADD, FILE_WRITE};
use agentsfleetd::supervisor::Supervisor;
use serde_json::json;

// Value: protects=a runner killed after its effect landed and replaced
// repeats no effect; fails_when=the claim is keyed by run, so the
// replacement's identical call creates a second schedule; why_new=claims
// were keyed by (run, call number); seam=two real runner processes, the
// daemon, live Postgres and the CI R2 bucket.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs real processes, Postgres, NATS, the CI R2 bucket and a KVM host: make test-integration-kvm"]
async fn a_replacement_runner_reuses_the_receipt_and_repeats_no_effect() -> Checked {
    let custody = Custody::from_env()?;
    let qstash = FakeQStash::start().await;
    let mut supervisor = Supervisor::new();
    let scene = crate::e2e_clock::scenario_with(&mut supervisor, &custody.knobs()).await;
    custody.seed(&scene).await?;
    let bag = json!({"token": QSTASH_TOKEN, "url": qstash.base(),
        "current_signing_key": "sig_current_fixture", "next_signing_key": "sig_next_fixture"});
    let bag = bag.to_string();
    seal(
        &scene.booted,
        custody.admin(),
        afd_cron::test_util::QSTASH_BAG,
        &bag,
        scene.seeded_at,
    )
    .await;
    let mut model = Model::start().await?;
    let (_replacement, token) = seed::configure(&scene, &model.base()).await?;
    let weekly = json!({"cron": WEEKLY, "timezone": KOLKATA, "message": "weekly check"});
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
        .call(CRON_ADD.name(), &weekly)?;
    let landed = first.next(&mut model).await?;
    assert_eq!(
        schedules_held(&scene, None).await,
        1,
        "the first runner's call landed"
    );
    let _first_log = first.kill().await?;

    let mut second = Worker::start(&scene, &token, &model)?;
    second
        .next(&mut model)
        .await?
        .call(CRON_ADD.name(), &weekly)?;
    let answered = second.next(&mut model).await?;
    assert_eq!(
        schedules_held(&scene, None).await,
        1,
        "the replacement's call read the receipt and created nothing"
    );
    answered.answer("scheduled once")?;
    drop(landed);
    let _second_log = second.stop().await?;
    model.finish().await?;
    supervisor.shutdown().await;
    scene.cleanup().await;
    Ok(())
}
