//! A runner killed while its save is still publishing leaves the turn on the
//! last committed generation, and another host restores exactly that.
//!
//! ```text
//!   save 1   quiesce ─► resume ─► begin ─► register ─► PUT ─► commit   the head
//!   save 2   quiesce ─► resume ─► begin ─► register …                  held
//!   SIGKILL                                     the head is still save 1
//!   host two restores save 1, byte for byte
//! ```
//!
//! The drill holds the workspace's checkpoint storage lock, which a
//! registration waits on and a begin does not take, so the second save is
//! past its resume and short of its commit when the kill lands.

use super::chain::{content, head, moved, note};
use super::{
    COMPLETED, Checked, Custody, NOTE_PATH, model::Asked, model::Model, proof, seed, worker::Worker,
};
use crate::e2e::Scenario;
use af_core::id::Uuid7;
use afr_tools::catalog::{FILE_READ, FILE_WRITE, RUN_COMMAND};
use agentsfleetd::supervisor::Supervisor;
use serde_json::json;
use sqlx::Connection as _;
use std::time::Duration;

/// The tool rounds the drill takes at most to commit a save, then to catch
/// one publishing.
const ROUNDS: usize = 10;
/// How long a round waits for its save's generation to show. A registration
/// held at the lock is answered nothing for longer than this, so a
/// generation seen within it is still publishing.
const PENDING_WAIT: Duration = Duration::from_secs(3);

/// Lists every entry under the workspace by its path, a file with the digest
/// of its bytes, the same way on both hosts.
const TREE: &str =
    "cd /workspace && find . -type d | sort && find . -type f -exec sha256sum {} + | sort";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_runner_killed_between_resume_and_commit_keeps_the_previous_generation() -> Checked {
    let custody = Custody::from_env()?;
    let mut supervisor = Supervisor::new();
    let scene = crate::e2e_clock::scenario_with(&mut supervisor, &custody.knobs()).await;
    custody.seed(&scene).await?;
    let mut model = Model::start().await?;
    let (replacement, token) = seed::configure(&scene, &model.base()).await?;
    let mut first = Worker::start(&scene, &scene.token, &model)?;
    let (step, committed, round, before) = saved(&scene, &mut first, &mut model).await?;
    let mut connection = scene.booted.database.acquire().await?;
    let mut held = connection.begin().await?;
    sqlx::query("SELECT id FROM identity.lock_workspace_storage($1)")
        .bind(&scene.workspace)
        .execute(&mut *held)
        .await?;
    let (unanswered, uncommitted) =
        publishing(&scene, &mut first, &mut model, (step, round)).await?;
    first.kill().await?;
    held.rollback().await?;
    drop(connection);
    assert_eq!(head(&scene).await?.as_ref(), Some(&committed));
    let deadline = proof::deadline(&scene).await?;
    let mut second = Worker::start(&scene, &token, &model)?;
    proof::no_early_issue(&scene, &replacement, deadline).await?;
    let resumed = second.next(&mut model).await?;
    let (resumed, note) = proof::observe(
        resumed,
        &mut second,
        &mut model,
        (FILE_READ.name(), &json!({"path": NOTE_PATH})),
    )
    .await?;
    assert!(note.contains(content(round).trim_end()), "{note}");
    let (resumed, after) = proof::observe(
        resumed,
        &mut second,
        &mut model,
        (RUN_COMMAND.name(), &json!({"command_line": TREE})),
    )
    .await?;
    assert_eq!(after, before, "the replacement holds the committed tree");
    assert_eq!(ready(&scene, &uncommitted).await?, None);
    proof::replacement(&scene, &replacement, deadline).await?;
    resumed.answer(COMPLETED)?;
    processed(&scene).await?;
    let second_log = second.stop().await?;
    assert!(second_log.contains("respawn_checkpoint_restored"));
    assert!(second_log.contains(committed.as_str()));
    drop(unanswered);
    model.finish().await?;
    supervisor.shutdown().await;
    scene.cleanup().await;
    Ok(())
}

/// Write and fingerprint the tree in one tool round. A separate read after
/// the commit could start a save of its own and race the storage lock.
async fn saved(
    scene: &Scenario,
    first: &mut Worker,
    model: &mut Model,
) -> Checked<(Asked, Uuid7, usize, String)> {
    let mut step = first.next(model).await?;
    for round in 0..ROUNDS {
        let contents = content(round);
        let command = format!(
            "cd /workspace && mkdir -p notes && printf '%s' '{contents}' > {NOTE_PATH} && {TREE}"
        );
        let (next, tree) = proof::observe(
            step,
            first,
            model,
            (RUN_COMMAND.name(), &json!({"command_line": command})),
        )
        .await?;
        moved(scene, None).await?;
        if let Some(committed) = head(scene).await? {
            return Ok((next, committed, round, tree));
        }
        step = next;
    }
    Err(format!("{ROUNDS} rounds committed no save").into())
}

/// Writes the note again, a new version each round after `round`, until a
/// save's generation shows, begun and neither committed nor abandoned: the
/// model request the run asked after it resumed, and that generation.
async fn publishing(
    scene: &Scenario,
    first: &mut Worker,
    model: &mut Model,
    (mut step, round): (Asked, usize),
) -> Checked<(Asked, Uuid7)> {
    let (mut rounds, mut shown) = (0, None);
    while shown.is_none() {
        assert!(rounds < ROUNDS, "{ROUNDS} rounds left no save publishing");
        rounds += 1;
        step.call(FILE_WRITE.name(), &note(round + rounds))?;
        // The run asks its model again without waiting for the publication.
        step = first.next(model).await?;
        shown = pending(scene).await?;
    }
    Ok((step, shown.ok_or("a publishing save")?))
}

/// The turn's generation that is neither committed nor abandoned, once it
/// shows; none when a round's save was skipped.
async fn pending(scene: &Scenario) -> Checked<Option<Uuid7>> {
    let shown = async {
        loop {
            let mut connection = scene.booted.database.acquire().await?;
            let found: Option<Uuid7> = sqlx::query_scalar(
                "SELECT id FROM runner.checkpoints
                 WHERE turn_id=$1 AND ready_at IS NULL AND abandoned_at IS NULL",
            )
            .bind(&scene.turn_id)
            .fetch_optional(&mut *connection)
            .await?;
            drop(connection);
            if found.is_some() {
                return Ok::<_, Box<dyn std::error::Error + Send + Sync>>(found);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    // A round whose save was skipped shows nothing within the wait.
    let found = tokio::time::timeout(PENDING_WAIT, shown).await.ok();
    Ok(found.transpose()?.flatten())
}

/// The generation's identifier when it ever committed; none when it is
/// still unready, or gone.
async fn ready(scene: &Scenario, generation: &Uuid7) -> Checked<Option<Uuid7>> {
    let mut connection = scene.booted.database.acquire().await?;
    Ok(
        sqlx::query_scalar(
            "SELECT id FROM runner.checkpoints WHERE id=$1 AND ready_at IS NOT NULL",
        )
        .bind(generation)
        .fetch_optional(&mut *connection)
        .await?,
    )
}

/// Waits for the turn to be processed, as the replacement's answer ends it.
async fn processed(scene: &Scenario) -> Checked {
    let settled = async {
        loop {
            let mut connection = scene.booted.database.acquire().await?;
            let done: Option<Uuid7> =
                sqlx::query_scalar("SELECT id FROM loops.done_turns WHERE id=$1 AND status=$2")
                    .bind(&scene.turn_id)
                    .bind(af_core::turn::status::PROCESSED)
                    .fetch_optional(&mut *connection)
                    .await?;
            drop(connection);
            if done.is_some() {
                return Ok::<_, Box<dyn std::error::Error + Send + Sync>>(());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(60), settled).await?
}
