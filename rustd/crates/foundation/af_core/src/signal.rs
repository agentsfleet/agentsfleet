//! Resolving when the process is asked to stop.
//!
//! Both signals are watched, because they arrive from different places and mean
//! the same thing here: SIGTERM from an orchestrator — Fly for `agentsfleetd`,
//! systemd for `agentsfleet-runner` — and SIGINT from a terminal.
//!
//! One implementation both binaries call, behind the `signal` feature so the
//! value layer links no runtime for a crate that does not stop processes. It
//! lives in a library rather than beside either `main` so the degraded path —
//! one handler registered instead of two — is reachable from a suite.

/// Resolves when the process is asked to stop.
pub async fn shutdown() {
    #[cfg(unix)]
    stop_on(
        tokio::signal::unix::SignalKind::terminate(),
        tokio::signal::unix::SignalKind::interrupt(),
    )
    .await;

    #[cfg(not(unix))]
    drop(tokio::signal::ctrl_c().await);
}

/// Resolves on `interrupt` or `terminate` whenever either handler registers.
///
/// Both kinds are parameters so a suite can force a registration failure via
/// an uncatchable kind (`SIGKILL`) through the same public call production
/// uses, proving that failing one handler falls back to the other rather than
/// shutting down immediately on an error.
#[cfg(unix)]
async fn stop_on(
    terminate: tokio::signal::unix::SignalKind,
    interrupt: tokio::signal::unix::SignalKind,
) {
    match (
        tokio::signal::unix::signal(terminate),
        tokio::signal::unix::signal(interrupt),
    ) {
        (Ok(mut term), Ok(mut intr)) => {
            tokio::select! {
                _ = term.recv() => {}
                _ = intr.recv() => {}
            }
        }
        (Err(_), Ok(mut intr)) => {
            let _ = intr.recv().await;
        }
        (Ok(mut term), Err(_)) => {
            let _ = term.recv().await;
        }
        (Err(_), Err(_)) => std::future::pending().await,
    }
}

/// [`stop_on`], for a suite that needs a registration which fails.
#[cfg(all(unix, feature = "test-util"))]
pub async fn stop_on_kind(terminate: tokio::signal::unix::SignalKind) {
    stop_on(terminate, tokio::signal::unix::SignalKind::interrupt()).await;
}

/// [`stop_on`] with both kinds chosen by the suite, so either fallback is testable.
#[cfg(all(unix, feature = "test-util"))]
pub async fn stop_on_kinds(
    terminate: tokio::signal::unix::SignalKind,
    interrupt: tokio::signal::unix::SignalKind,
) {
    stop_on(terminate, interrupt).await;
}
