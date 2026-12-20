//! The process owns booted pools until supervised shutdown has joined their borrowers.

use super::{BootFailure, Booted, boot_configured};
use crate::daemon::{Daemon, Outcome};
use crate::preflight::BootConfig;
use crate::supervisor::Supervisor;

/// Runs the daemon to completion, then drops what it borrowed.
///
/// The last line is the point: `booted` — the pools — is dropped only after
/// `Daemon::run` has cancelled and JOINED every task, which is invariant C2
/// expressed as the order of two statements the compiler will not let you swap.
///
/// `port` is already resolved — [`crate::cli`] took it from `--port`, the
/// `PORT` fallback, or [`super::DEFAULT_PORT`], and rejected anything unusable before
/// this was called. Nothing here re-reads the environment for it.
///
/// # Errors
/// Returns the boot stage that could not complete: an environment naming every
/// fault at once, a datastore that would not answer, or a port that would not
/// bind. Serving never starts in any of those cases.
pub async fn run<F>(config: BootConfig, port: u16, signal: F) -> Result<Outcome, BootFailure>
where
    F: Future<Output = ()> + Send,
{
    let server = config.runtime.operations.tuning.server;
    // Arm the shutdown signal future immediately before boot begins so a SIGTERM
    // or SIGINT arriving during startup registers its OS handler on tick 1 and
    // transitions cleanly into graceful shutdown once boot finishes.
    tokio::pin!(signal);
    let mut signaled_during_boot = false;
    let (supervisor, booted) = {
        let boot = boot_supervised(config, port, server.task_join_timeout);
        tokio::pin!(boot);
        loop {
            tokio::select! {
                biased;
                result = &mut boot => break result?,
                () = &mut signal, if !signaled_during_boot => {
                    signaled_during_boot = true;
                }
            }
        }
    };
    show_banner(&booted);

    // A failed native listener must stop the process rather than leave a healthy public API
    // advertising a runner service that no longer has a listener or scheduler.
    let shutdown = async move {
        if !signaled_during_boot {
            signal.await;
        }
    };
    let outcome = Daemon::new(supervisor)
        .with_drain_timeout(server.drain_timeout)
        .draining(booted.drain.clone())
        .run(booted.serving_failed.cancelled(), shutdown)
        .await;

    // C2, as two statements the compiler will not let you swap: the pools are
    // dropped only after a shutdown that joined every task reading through them.
    drop(booted);
    Ok(outcome)
}

/// Boots under a fresh supervisor, shutting it down if boot fails.
///
/// # Errors
/// Returns the boot failure, after the supervisor holding whatever boot had
/// already spawned has been shut down.
async fn boot_supervised(
    config: BootConfig,
    port: u16,
    join_timeout: std::time::Duration,
) -> Result<(Supervisor, Booted), BootFailure> {
    let mut supervisor = Supervisor::new().with_join_timeout(join_timeout);
    // Not `?`, for [`super::open`]'s reason one stage later. Once `super::open_telemetry` has
    // handed the exporters over, the thing that delivers them is a supervised
    // task waiting on the cancellation token — and a supervisor that is dropped
    // rather than shut down never cancels it. A bind that fails after that
    // handoff would take the whole boot's records with it, silently.
    //
    // `shutdown` consumes the supervisor, which is why this is a match: the
    // borrow `boot` held has to end before the move.
    let booted = match boot_configured(config, port, &mut supervisor).await {
        Ok(booted) => booted,
        Err(failure) => {
            // The supervisor logs each task that would not stop by name, so the
            // report adds nothing to the boot failure returned here.
            drop(supervisor.shutdown().await);
            return Err(failure);
        }
    };
    Ok((supervisor, booted))
}

/// Prints the startup banner: where this daemon listens and which datastore
/// roles it opened.
fn show_banner(booted: &Booted) {
    crate::banner::show(
        env!("CARGO_PKG_VERSION"),
        &[
            format!("listening {}", booted.address),
            format!("postgres:{}", booted.database.role().tag()),
        ],
        std::process::id(),
    );
}
