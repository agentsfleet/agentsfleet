//! A killed runner whose turn saved a full manifest and deltas over it
//! restores the whole chain on another host.
//!
//! The workspace is seeded with enough entries that its full manifest spans
//! more pages than the deltas the drill writes, so the save keeps writing
//! deltas instead of a full manifest again.

use super::{
    ACCEPTED, COMPLETED, Checked, Custody, LATER_INPUT, NOTE, NOTE_PATH, SAVED_INPUT, model::Asked,
    model::Model, proof, seed, worker::Worker,
};
use crate::e2e::Scenario;
use af_core::id::Uuid7;
use afr_tools::catalog::{FILE_READ, FILE_WRITE, RUN_COMMAND};
use agentsfleetd::supervisor::Supervisor;
use serde_json::json;
use std::time::Duration;

/// Where the seeded entries go, inside the workspace.
const SEED_DIRECTORY: &str = "seeded";
/// Each seeded name's length: long, so the bytes a page holds bound how many
/// entries it lists.
const SEED_NAME_BYTES: usize = 200;
/// The number the first seeded name ends in. Every later one is as wide, so the
/// shell pads each with one string and starts no process to name a file.
const FIRST_SEED: usize = 100_000;
/// The deltas the drill needs over its full manifest before the kill.
const DELTAS: usize = 3;
/// The tool rounds the drill takes at most to reach them, and then to save
/// the input the run folded in.
const ROUNDS: usize = 10;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_killed_runner_restores_a_delta_chain_on_another_host() -> Checked {
    let custody = Custody::from_env()?;
    let mut supervisor = Supervisor::new();
    let scene = crate::e2e_clock::scenario_with(&mut supervisor, &custody.knobs()).await;
    custody.seed(&scene).await?;
    let mut model = Model::start().await?;
    let (replacement, token) = seed::configure(&scene, &model.base()).await?;
    let mut first = Worker::start(&scene, &scene.token, &model)?;
    let mut step = first.next(&mut model).await?;
    step.call(FILE_WRITE.name(), &note(0))?;
    step = first.next(&mut model).await?;
    let (next, made) = proof::observe(
        step,
        &mut first,
        &mut model,
        (RUN_COMMAND.name(), &json!({"command_line": seed_command()})),
    )
    .await?;
    step = next;
    let seeded = seed_count();
    assert!(
        made.contains(&count_line(seeded)),
        "the seed was made: {made}"
    );
    let mut round = 1;
    while deltas(&scene).await? < DELTAS {
        assert!(
            round < ROUNDS,
            "{ROUNDS} saves left fewer than {DELTAS} deltas"
        );
        let head = head(&scene).await?;
        step.call(FILE_WRITE.name(), &note(round))?;
        step = first.next(&mut model).await?;
        moved(&scene, head.as_ref()).await?;
        round += 1;
    }
    let written = content(round - 1);
    let covered = seed::fold(&scene, SAVED_INPUT).await?;
    let interrupted = accepted(&scene, (&mut first, &mut model), step, &covered).await?;
    assert!(deltas(&scene).await? >= DELTAS, "the head is a delta chain");
    let later = seed::fold(&scene, LATER_INPUT).await?;
    first.kill().await?;
    let deadline = proof::deadline(&scene).await?;
    let mut second = Worker::start(&scene, &token, &model)?;
    proof::no_early_issue(&scene, &replacement, deadline).await?;
    let resumed = second.next(&mut model).await?;
    let checkpoint = proof::checkpoint(&scene, &covered).await?;
    proof::prefix(&resumed.body, &[ACCEPTED, SAVED_INPUT, LATER_INPUT]);
    let (resumed, read) = proof::observe(
        resumed,
        &mut second,
        &mut model,
        (FILE_READ.name(), &json!({"path": NOTE_PATH})),
    )
    .await?;
    assert!(
        read.contains(written.trim_end()),
        "the last delta's note came back: {read}"
    );
    let (resumed, listed) = proof::observe(
        resumed,
        &mut second,
        &mut model,
        (
            RUN_COMMAND.name(),
            &json!({"command_line": count_command()}),
        ),
    )
    .await?;
    assert!(
        listed.contains(&count_line(seeded)),
        "every entry of the full manifest came back: {listed}"
    );
    let winner = proof::replacement(&scene, &replacement, deadline).await?;
    proof::adopted(&scene, &winner, &[covered.clone(), later.clone()]).await?;
    resumed.answer(COMPLETED)?;
    // The replacement asked three times: on resuming, and after each call.
    proof::settled(&scene, &winner, &[covered, later], 3).await?;
    let second_log = second.stop().await?;
    assert!(second_log.contains(checkpoint.as_str()));
    drop(interrupted);
    model.finish().await?;
    supervisor.shutdown().await;
    scene.cleanup().await;
    Ok(())
}

/// The `file_write` arguments of the note's `round`th version.
pub(super) fn note(round: usize) -> serde_json::Value {
    json!({"path": NOTE_PATH, "content": content(round)})
}

/// What the note's `round`th version holds.
pub(super) fn content(round: usize) -> String {
    format!("{NOTE}round {round}\n")
}

/// The entries the seed makes: names whose pages outnumber the deltas the
/// drill keeps, with the fold's, so a full manifest of the tree outnumbers the
/// chain.
fn seed_count() -> usize {
    let pages = DELTAS + 2;
    pages * af_wire::run::TURN_CHECKPOINT_PAGE_BYTES / SEED_NAME_BYTES + 1
}

/// What the seed's and the count's commands print, so a result names how many
/// entries the directory holds.
fn count_line(count: usize) -> String {
    format!("seeded={count}")
}

/// Counts the seeded directory's entries, in the workspace the run's tools
/// work in.
fn count_command() -> String {
    format!("echo seeded=$(ls {SEED_DIRECTORY} | wc -l)")
}

/// Makes the empty files whose long names fill more manifest pages than the
/// deltas the drill keeps, and counts them.
fn seed_command() -> String {
    let end = FIRST_SEED + seed_count();
    let padding = "0".repeat(SEED_NAME_BYTES - FIRST_SEED.to_string().len());
    format!(
        "mkdir {SEED_DIRECTORY} && cd {SEED_DIRECTORY} && i={FIRST_SEED} && \
         while [ $i -lt {end} ]; do : > {padding}$i; i=$((i+1)); done && \
         cd .. && {}",
        count_command()
    )
}

/// The turn's head generation, when it has one.
pub(super) async fn head(scene: &Scenario) -> Checked<Option<Uuid7>> {
    let mut connection = scene.booted.database.acquire().await?;
    Ok(sqlx::query_scalar(
        "SELECT (SELECT head_checkpoint_id FROM runner.checkpoint_heads WHERE turn_id=$1)",
    )
    .bind(&scene.turn_id)
    .fetch_one(&mut *connection)
    .await?)
}

/// Waits for the head to move off `before`, as the round's publication
/// commits after the run resumed; a save that skipped leaves it, and the
/// drill goes on.
pub(super) async fn moved(scene: &Scenario, before: Option<&Uuid7>) -> Checked {
    let wait = async {
        while head(scene).await?.as_ref() == before {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    };
    match tokio::time::timeout(Duration::from_secs(30), wait).await {
        Ok(moved) => moved,
        Err(_skipped) => Ok(()),
    }
}

/// Answers `step` with the accepted answer while `fold` waits unread, then
/// has the first host commit a generation that covers both: the model request
/// the run is left asking.
///
/// The run folds the input in after its answer and asks again, and the
/// boundary before that ask saves both. A save publishes after its run
/// resumed, so its generation becomes the head after the request is asked;
/// and a boundary that finds the save before it still publishing takes none,
/// which leaves the cover to a later boundary. So the drill waits for the
/// head to move, and has the run read the note, which changes nothing a save
/// holds, for one more boundary each time the head does not cover the fold.
pub(super) async fn accepted(
    scene: &Scenario,
    (first, model): (&mut Worker, &mut Model),
    step: Asked,
    fold: &Uuid7,
) -> Checked<Asked> {
    let mut before = head(scene).await?;
    step.answer(ACCEPTED)?;
    let mut step = first.next(model).await?;
    let mut rounds = 0;
    loop {
        moved(scene, before.as_ref()).await?;
        if covers(scene, fold).await? {
            return Ok(step);
        }
        if rounds == ROUNDS {
            first.tell()?;
            let saved = generations(scene).await?;
            return Err(format!(
                "{ROUNDS} more boundaries committed no save of the folded input; the turn's \
                 generations, each with whether it is ready, abandoned and the folds it covers: \
                 {saved:?}"
            )
            .into());
        }
        rounds += 1;
        before = head(scene).await?;
        step.call(FILE_READ.name(), &json!({"path": NOTE_PATH}))?;
        step = first.next(model).await?;
    }
}

/// Whether the turn's head generation covers `fold`.
async fn covers(scene: &Scenario, fold: &Uuid7) -> Checked<bool> {
    let mut connection = scene.booted.database.acquire().await?;
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM runner.checkpoint_heads t
            JOIN runner.checkpoints c ON c.id=t.head_checkpoint_id
            WHERE t.turn_id=$1 AND $2 = ANY(c.covered_fold_ids))",
    )
    .bind(&scene.turn_id)
    .bind(fold)
    .fetch_one(&mut *connection)
    .await?)
}

/// Every generation the turn's saves began, oldest first: its number, whether
/// it is ready, whether it is abandoned, and the folds it covers once ready.
async fn generations(scene: &Scenario) -> Checked<Vec<(i64, bool, bool, Option<Vec<Uuid7>>)>> {
    let mut connection = scene.booted.database.acquire().await?;
    Ok(sqlx::query_as(
        "SELECT generation,ready_at IS NOT NULL,abandoned_at IS NOT NULL, covered_fold_ids
        FROM runner.checkpoints WHERE turn_id=$1 ORDER BY generation",
    )
    .bind(&scene.turn_id)
    .fetch_all(&mut *connection)
    .await?)
}

/// The deltas between the turn's head and the full manifest its chain starts
/// from, which has no parent.
async fn deltas(scene: &Scenario) -> Checked<usize> {
    let mut connection = scene.booted.database.acquire().await?;
    let parents: Vec<Option<Uuid7>> = sqlx::query_scalar(
        "WITH RECURSIVE chain(id, parent) AS (
            SELECT c.id, c.parent_checkpoint_id FROM runner.checkpoint_heads t
            JOIN runner.checkpoints c ON c.id=t.head_checkpoint_id WHERE t.turn_id=$1
            UNION ALL
            SELECT c.id, c.parent_checkpoint_id FROM runner.checkpoints c
            JOIN chain ON c.id=chain.parent)
        SELECT parent FROM chain",
    )
    .bind(&scene.turn_id)
    .fetch_all(&mut *connection)
    .await?;
    Ok(parents.iter().filter(|parent| parent.is_some()).count())
}
