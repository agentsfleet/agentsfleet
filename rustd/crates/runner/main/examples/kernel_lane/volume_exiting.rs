//! A monitor that exits on a read nothing answers while a thread of the
//! runner lets its sandbox go: the order a kill never takes.
//!
//! ```text
//!   the origin holds the guest's read
//!   the monitor is ended from outside   its last close waits on that read,
//!                                       holding the drive's open lock
//!   the sandbox is dropped              no kill, no destroy: the drive ends
//!                                       its disk first, so the read fails,
//!                                       the monitor's close returns, and the
//!                                       drop opens no drive and waits on none
//! ```
//!
//! The driver fails a dead server's requests only once the queue's ring is
//! closed, and a thread waiting on that lock keeps it open, so this order
//! once left three tasks no signal reached. The bound each step is held to
//! is the kernel's own, `kernel.hung_task_timeout_secs`.

use std::sync::Arc;
use std::time::Duration;

use af_chunk_store::ChunkStore;
use af_core::id::Uuid7;
use afr_engine::{Engine, Sandbox, Sweep};
use libtest_mimic::Failed;
use rustix::process::{Pid, Signal, kill_process};

use crate::firecracker::monitors_naming;
use crate::lane::{id_of, isolated};
use crate::run::{expect, shell};
use crate::volume_faults::{Faulty, POLL, READ_FILE, restored};

/// Where the kernel names how long a task may sit in uninterruptible sleep
/// before it reports it, and the state letter of such a task.
const HUNG_TASK_TIMEOUT: &str = "/proc/sys/kernel/hung_task_timeout_secs";
const UNINTERRUPTIBLE: &str = "D";
/// The processes whose tasks a trial answers for: a monitor, and this lane.
const OURS: [&str; 2] = ["firecracker", "kernel_lane"];

/// Ends a restored sandbox's monitor from outside while its origin holds
/// the guest's read, lets the sandbox go on a thread of this lane, and
/// finds the drive gone and no task stuck, each within `bound`.
pub(crate) async fn let_go_while_its_monitor_exits(
    engine: &dyn Engine,
    bound: Duration,
) -> Result<(), Failed> {
    let id = id_of("volume-exiting");
    let faulty = Arc::new(Faulty::default());
    let store: Arc<dyn ChunkStore> = Arc::<Faulty>::clone(&faulty);
    let sandbox = engine
        .prepare(isolated(engine, &id)?.with_store(&store))
        .await?;
    let dropped = exiting_then_dropped(sandbox, &faulty, &id, bound).await;
    // Whatever was found, the origin holds no read past here, and what the
    // drop left of the sandbox goes as a runner's leftover does.
    faulty.let_go();
    let swept = engine.sweep(Sweep::Sandbox(&id)).await;
    dropped?;
    swept?;
    let layer = afr_volume::layer(afr_volume::Layer::default());
    expect(
        layer.delete_leftovers(id.as_str()) == 0,
        "the dropped sandbox's drive is removed with it",
    )?;
    let cleared = tokio::time::timeout(bound, unstuck()).await;
    expect(
        cleared.is_ok(),
        format!(
            "no task is left in uninterruptible sleep, found {:?}",
            uninterruptible()
        ),
    )
}

/// Stalls `sandbox`'s origin under a read, ends its monitor with a signal
/// no kill of the engine's sent, waits until the monitor's exit sits on
/// that read, and drops the sandbox: the drop returns within `bound`.
async fn exiting_then_dropped(
    sandbox: Box<dyn Sandbox>,
    faulty: &Faulty,
    id: &Uuid7,
    bound: Duration,
) -> Result<(), Failed> {
    let held = async {
        restored(&*sandbox).await?;
        faulty.stall();
        let reading = sandbox.agent().spawn(&shell(READ_FILE)).await?;
        faulty.holds_a_read().await?;
        Ok::<_, Failed>(reading)
    };
    let reading = match held.await {
        Ok(reading) => reading,
        Err(failed) => {
            sandbox.destroy().await?;
            return Err(failed);
        }
    };
    for monitor in monitors_naming(id.as_str())? {
        let pid = monitor.parse().ok().and_then(Pid::from_raw);
        kill_process(
            pid.ok_or("a monitor has a process identifier")?,
            Signal::KILL,
        )?;
    }
    let exiting = async {
        while !uninterruptible().is_ok_and(|stuck| stuck.iter().any(|task| task.ends_with(OURS[0])))
        {
            tokio::time::sleep(POLL).await;
        }
    };
    let waits = tokio::time::timeout(bound, exiting).await;
    drop(reading);
    let mut dropping = tokio::task::spawn_blocking(move || drop(sandbox));
    let dropped = tokio::time::timeout(bound, &mut dropping).await;
    if dropped.is_err() {
        // Still held: the origin fails its read, so the thread that drops
        // the sandbox is not left waiting when this trial has failed.
        faulty.let_go();
        let _ended = tokio::time::timeout(bound, dropping).await;
    }
    expect(
        waits.is_ok(),
        "the monitor's exit waits on the read its origin holds",
    )?;
    expect(
        matches!(dropped, Ok(Ok(()))),
        "the sandbox is let go while its monitor exits on a held read",
    )
}

/// Returns once no task of a monitor or of this lane is in uninterruptible
/// sleep. A task doing input and output passes through that sleep, so one
/// is stuck only if it is still there when the kernel's bound ends.
pub(crate) async fn unstuck() {
    while !uninterruptible().is_ok_and(|stuck| stuck.is_empty()) {
        tokio::time::sleep(POLL).await;
    }
}

/// How long the kernel lets a task sit in uninterruptible sleep before it
/// reports it hung.
pub(crate) fn hung_task_timeout() -> Result<Duration, Failed> {
    let seconds: u64 = std::fs::read_to_string(HUNG_TASK_TIMEOUT)?.trim().parse()?;
    expect(seconds > 0, "the kernel reports hung tasks")?;
    Ok(Duration::from_secs(seconds))
}

/// Every task of a monitor or of this lane that sits in uninterruptible
/// sleep, by its name and its process. A task is whose its process is: a
/// monitor's threads carry names of their own.
pub(crate) fn uninterruptible() -> Result<Vec<String>, Failed> {
    let mut stuck = Vec::new();
    for process in std::fs::read_dir("/proc")?.flatten() {
        let whose = std::fs::read_to_string(process.path().join("comm")).unwrap_or_default();
        if !OURS.iter().any(|ours| whose.contains(ours)) {
            continue;
        }
        let Ok(tasks) = std::fs::read_dir(process.path().join("task")) else {
            continue;
        };
        for task in tasks.flatten() {
            let Ok(stat) = std::fs::read_to_string(task.path().join("stat")) else {
                continue;
            };
            // `pid (comm) state …`: the name may hold spaces, so the state
            // is read after its closing bracket.
            let Some((named, rest)) = stat.rsplit_once(") ") else {
                continue;
            };
            if rest.split(' ').next() == Some(UNINTERRUPTIBLE) {
                let named = named.split_once('(').map_or(named, |(_, name)| name);
                stuck.push(format!("{named} of {}", whose.trim()));
            }
        }
    }
    Ok(stuck)
}
