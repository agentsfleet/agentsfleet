//! A killed supervisor resumes authenticated ordinary history and its
//! workspace, checkpointed through real R2, on another host.
mod chain;
mod effect_receipt;
mod handoff;
mod model;
mod population;
mod process;
mod proof;
mod seed;
mod uncommitted;
mod worker;

use afr_tools::catalog::{FILE_READ, FILE_WRITE};
use agentsfleetd::supervisor::Supervisor;
use model::Model;
use serde_json::json;
use worker::Worker;

use crate::custody::{Checked, Custody};

const ACCEPTED: &str = "accepted answer A";
const COMPLETED: &str = "completed answer B";
const SAVED_INPUT: &str = "follow-up captured before the crash";
const LATER_INPUT: &str = "follow-up admitted after the checkpoint";
/// The file the first host writes, which only a restore can put on the second.
const NOTE_PATH: &str = "notes/handoff.md";
const NOTE: &str = "written on the first host before it died\n";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn killed_runner_mid_turn_restarts_on_another_host() -> Checked {
    let custody = Custody::from_env()?;
    let mut supervisor = Supervisor::new();
    let scene = crate::e2e_clock::scenario_with(&mut supervisor, &custody.knobs()).await;
    custody.seed(&scene).await?;
    let mut model = Model::start().await?;
    let (replacement, token) = seed::configure(&scene, &model.base()).await?;
    let mut first = Worker::start(&scene, &scene.token, &model)?;
    let note = json!({"path": NOTE_PATH, "content": NOTE});
    let initial = first.next(&mut model).await?;
    initial.call(FILE_WRITE.name(), &note)?;
    let written = first.next(&mut model).await?;
    proof::wrote(&written.body);
    // The file's save publishes while the run asks on, and a boundary that
    // found it publishing would take no save of the answer: its commit first.
    chain::moved(&scene, None).await?;
    let covered = seed::fold(&scene, SAVED_INPUT).await?;
    let interrupted = chain::accepted(&scene, (&mut first, &mut model), written, &covered).await?;
    proof::prefix(&interrupted.body, &[ACCEPTED, SAVED_INPUT]);
    let later = seed::fold(&scene, LATER_INPUT).await?;
    let first_log = first.kill().await?;
    assert!(
        first_log.contains("respawn_checkpoint_committed"),
        "the first host's run read no save's receipt: {first_log}"
    );
    let deadline = proof::deadline(&scene).await?;
    let mut second = Worker::start(&scene, &token, &model)?;
    proof::no_early_issue(&scene, &replacement, deadline).await?;
    let resumed = second.next(&mut model).await?;
    let checkpoint = proof::checkpoint(&scene, &covered).await?;
    proof::prefix(&resumed.body, &[ACCEPTED, SAVED_INPUT, LATER_INPUT]);
    // The replacement's workspace started empty: only the restore put the file there.
    let (resumed, read) = proof::observe(
        resumed,
        &mut second,
        &mut model,
        (FILE_READ.name(), &json!({"path": NOTE_PATH})),
    )
    .await?;
    assert!(
        read.contains(NOTE.trim_end()),
        "the replacement host's workspace holds the first host's file: {read}"
    );
    let winner = proof::replacement(&scene, &replacement, deadline).await?;
    proof::adopted(&scene, &winner, &[covered.clone(), later.clone()]).await?;
    resumed.answer(COMPLETED)?;
    // The replacement asked twice: on resuming, and after its read.
    proof::settled(&scene, &winner, &[covered, later], 2).await?;
    proof::quarantined(&scene).await?;
    let second_log = second.stop().await?;
    assert!(second_log.contains("respawn_checkpoint_restored"));
    assert!(second_log.contains(checkpoint.as_str()));
    drop(interrupted);
    model.finish().await?;
    supervisor.shutdown().await;
    scene.cleanup().await;
    Ok(())
}

#[test]
fn every_storage_knob_is_kept_from_the_runners() {
    for knob in crate::custody::KNOBS {
        assert!(
            knob.starts_with(worker::STORAGE_KNOB_PREFIX),
            "{knob} would reach a runner process"
        );
    }
}
