//! A block layer that is missing or killed never serves a run.
//!
//! ```text
//!   no driver     a lane started where the driver's control device is hidden
//!                 refuses to set up, naming `ublk`
//!   server ends   mid-write, as a kill ends it ─► a new server is attached to
//!                 the same device ─► the guest's writer finishes, and its
//!                 synced file reads back
//!   no re-attach  the device is gone ─► the sandbox reads ended, which ends
//!                 its run as unavailable, and nothing is published from it
//! ```
//!
//! The server is the runner's own threads, so the kill is the server's end
//! as the driver sees a killed one: it stops between two requests and
//! answers nothing it had taken, which the driver then issues again.

use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use af_chunk_store::{ChunkStore, MemoryStore};
use af_guest_wire::Ending;
use afr_engine::{Engine as _, Sandbox, SandboxState, fresh_sandbox_id};
use afr_volume::testing;
use libtest_mimic::Failed;

use crate::lane::{Lane, id_of, isolated};
use crate::run::{expect, run, runtime, shell, within};
use crate::trials::Body;

/// Writes a file of random bytes, flushes it to the drive and prints its
/// digest, read back past the guest's own cache.
const WRITE_SYNCED: &str = "dd if=/dev/urandom of=/workspace/synced bs=1M count=8 2>/dev/null \
     && sync && dd if=/workspace/synced iflag=direct bs=1M 2>/dev/null | sha256sum";
/// Prints the synced file's digest, read from the drive.
const READ_SYNCED: &str = "dd if=/workspace/synced iflag=direct bs=1M 2>/dev/null | sha256sum";
/// Writes block after block, each flushed before the next, so the server
/// holds a request at almost any instant; says how it ended.
const WRITE_ON: &str = "dd if=/dev/zero of=/workspace/mid.bin bs=64k count=20000 \
     oflag=direct,dsync 2>/dev/null; echo \"writer=$?\"";
/// What the writer prints when every block was written.
const WRITTEN: &str = "writer=0";
/// How long the writer runs before its server is ended.
const KILL_AFTER: Duration = Duration::from_secs(1);
/// How long the writer may take through its server's end: what its device's
/// rate allows it, with room for the pause.
const WRITER_TIMEOUT: Duration = Duration::from_secs(180);
/// How long a sandbox whose device is gone may take to read ended, and how
/// often it is read.
const ENDS_WITHIN: Duration = Duration::from_secs(30);
const ENDS_POLL: Duration = Duration::from_millis(50);
/// What a lane that could not set up says first, and how a host without the
/// driver is named.
const NOT_SET_UP: &str = "could not set up";
const NO_DRIVER: &str = "ublk is unavailable";

/// The trial, by the name the lane reports it under.
pub(crate) const TRIALS: &[(&str, Body)] = &[(
    "test_a_block_layer_that_is_missing_or_killed_ends_closed",
    missing_or_killed,
)];

fn missing_or_killed(lane: &Lane) -> Result<(), Failed> {
    refuses_without_the_driver()?;
    runtime().block_on(async {
        attaches_again_after_a_kill(lane).await?;
        ends_closed_when_it_cannot_attach_again(lane).await
    })
}

/// A lane started in a mount namespace where a plain file hides the
/// driver's control device boots as a host without `ublk_drv` does: it
/// refuses to set up, naming `ublk`, and builds nothing.
fn refuses_without_the_driver() -> Result<(), Failed> {
    let hiding = tempfile::NamedTempFile::new()?;
    let refused = Command::new("unshare")
        .args(["--mount", "--propagation", "private", "sh", "-c"])
        .arg("mount --bind \"$1\" \"$2\" && exec \"$3\" --list")
        .arg("sh")
        .arg(hiding.path())
        .arg(afr_volume::layer::ublk::CONTROL_PATH)
        .arg(std::env::current_exe()?)
        .output()?;
    let said = String::from_utf8_lossy(&refused.stderr);
    expect(
        !refused.status.success() && said.contains(NOT_SET_UP) && said.contains(NO_DRIVER),
        format!("a host without the driver is refused naming ublk, got {said:?}"),
    )
}

/// The server ends mid-write and a new one is attached to the same device:
/// the writer, paused through it, writes every block, the file synced
/// before reads back, and the sandbox still serves.
async fn attaches_again_after_a_kill(lane: &Lane) -> Result<(), Failed> {
    let engine = lane.microvms()?;
    let id = id_of("volume-killed");
    let sandbox = engine.prepare(isolated(&engine, &id)?).await?;
    within(sandbox, async |sandbox| {
        let agent = sandbox.agent();
        let synced = run(agent, shell(WRITE_SYNCED)).await?.output;
        let writer = afr_engine::conformance::run_within(agent, shell(WRITE_ON), WRITER_TIMEOUT);
        let (written, killed) = tokio::join!(writer, async {
            tokio::time::sleep(KILL_AFTER).await;
            testing::kill_server(id.as_str())
        });
        let written = written?;
        let read_back = run(agent, shell(READ_SYNCED)).await?.output;
        expect(killed, "the sandbox's volume had a server to end")?;
        expect(
            testing::attached_again(id.as_str()) == Some(1),
            "one new server was attached to the device",
        )?;
        expect(
            written.ending == Ending::Exited(0) && written.output.trim() == WRITTEN,
            format!("the writer wrote every block through the pause, got {written:?}"),
        )?;
        expect(
            !synced.trim().is_empty() && read_back == synced,
            format!("the synced file reads back, got {read_back:?} for {synced:?}"),
        )?;
        expect(
            sandbox.state() == SandboxState::Running,
            "the sandbox still serves",
        )
    })
    .await
}

/// The device is deleted behind its server, so none attaches again: the
/// sandbox reads ended, a save publishes nothing, and the store names none.
async fn ends_closed_when_it_cannot_attach_again(lane: &Lane) -> Result<(), Failed> {
    let engine = lane.microvms()?;
    let id = id_of("volume-severed");
    let memory = Arc::new(MemoryStore::default());
    let store: Arc<dyn ChunkStore> = Arc::<MemoryStore>::clone(&memory);
    let sandbox = engine
        .prepare(isolated(&engine, &id)?.with_store(&store))
        .await?;
    within(sandbox, async |sandbox| {
        run(sandbox.agent(), shell("echo kept > /workspace/kept; sync")).await?;
        let severed = testing::delete_behind(id.as_str())?;
        let ended = tokio::time::timeout(ENDS_WITHIN, ended(sandbox)).await;
        let snapshots = sandbox.snapshots().ok_or("the sandbox offers snapshots")?;
        let saved = fresh_sandbox_id();
        let taken = snapshots.take(saved.clone()).await;
        expect(severed, "the sandbox's volume had a device to delete")?;
        expect(
            ended.is_ok(),
            "a sandbox whose device no server answers reads ended",
        )?;
        expect(
            testing::attached_again(id.as_str()) == Some(0),
            "no server was attached again",
        )?;
        expect(
            taken.is_err()
                && af_chunk_store::ChunkSource::blocks(&*memory, &saved)
                    .await
                    .is_err(),
            "nothing is published from that device",
        )
    })
    .await
}

/// Returns once `sandbox` reads ended.
async fn ended(sandbox: &dyn Sandbox) {
    while sandbox.state() != SandboxState::Ended {
        tokio::time::sleep(ENDS_POLL).await;
    }
}
