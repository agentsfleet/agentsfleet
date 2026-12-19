//! The degraded stop: one handler registered instead of two.
//!
//! `shutdown` watches SIGTERM and SIGINT, and declines to refuse boot when the
//! first of those will not register — one handler still stops the process, and
//! a daemon that would not start over it would be strictly worse. That branch
//! is the kind of code nobody exercises until the day it matters, so it is
//! exercised here.
//!
//! # How a registration is made to fail
//!
//! Tokio refuses the signals a process cannot catch, so
//! `SignalKind::from_raw(SIGKILL)` fails through the same public call SIGTERM
//! goes through. That is why [`af_core::signal::stop_on_kind`] takes the
//! kind as an argument: nothing else about a real SIGTERM registration can be
//! made to fail on demand.
//!
//! # Why raising a signal at the test process is safe here
//!
//! SIGINT's default disposition is to terminate. The guard registered on the
//! first line replaces that disposition for the whole process BEFORE anything
//! is raised, so by the time `kill(1)` runs there is a handler to catch it.
//!
//! The process is shared: this file is a module of the `core_suite` binary
//! (`tests/core_suite.rs`), and its signals reach every test running beside
//! it. That stays harmless because no other module registers a signal or
//! awaits `shutdown`, and tokio never unregisters a handler once installed, so
//! a SIGINT sent after the first guard terminates nothing.
#![cfg(all(unix, feature = "signal", feature = "test-util"))]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::process::Command;
use std::time::Duration;

use tokio::signal::unix::{SignalKind, signal};

/// The signal number no process may catch, which is the point of using it.
const SIGKILL: i32 = 9;

/// How long the fallback is given to observe an interrupt.
const PATIENCE: Duration = Duration::from_secs(10);

/// How often the interrupt is re-sent while waiting.
const RETRY: Duration = Duration::from_millis(50);

/// Sends SIGINT to this process.
///
/// Through `kill(1)` rather than `libc::raise`: this test crate declares no
/// `libc` dependency and writes no unsafe code, and one fork per retry is
/// nothing against a test that is waiting on a signal anyway.
fn interrupt_self() {
    let sent = Command::new("kill")
        .args(["-INT", &std::process::id().to_string()])
        .status()
        .expect("kill(1) runs");
    assert!(sent.success(), "SIGINT was delivered to this process");
}

/// A terminate kind that will not register leaves the interrupt handler working.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_kind_that_will_not_register_falls_back_to_interrupt() {
    let _guard = signal(SignalKind::interrupt()).expect("SIGINT registers, replacing its default");

    assert!(
        signal(SignalKind::from_raw(SIGKILL)).is_err(),
        "the premise: SIGKILL is a registration that fails, which SIGTERM never does"
    );

    let stopping = tokio::spawn(af_core::signal::stop_on_kind(SignalKind::from_raw(SIGKILL)));

    // Re-sent rather than sent once: an interrupt that lands before the task
    // has polled its `ctrl_c` future is not delivered to it, and retrying is
    // cheaper and steadier than sleeping long enough to be sure it has.
    let observed = tokio::time::timeout(PATIENCE, async {
        while !stopping.is_finished() {
            interrupt_self();
            tokio::time::sleep(RETRY).await;
        }
    })
    .await;

    assert!(
        observed.is_ok(),
        "with SIGTERM unregistered, SIGINT alone must still stop the process"
    );
    stopping.await.expect("the fallback path did not panic");
}

/// A drain that has begun still hears the operator: `shutdown` resolves once
/// per signal, so a process awaiting it a second time is stopped by a second
/// SIGINT rather than swallowing it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_shutdown_resolves_again_for_a_second_signal() {
    let _guard = signal(SignalKind::interrupt()).expect("SIGINT registers, replacing its default");

    for round in ["the first signal", "the second signal"] {
        let stopping = tokio::spawn(af_core::signal::shutdown());
        let observed = tokio::time::timeout(PATIENCE, async {
            while !stopping.is_finished() {
                interrupt_self();
                tokio::time::sleep(RETRY).await;
            }
        })
        .await;

        assert!(observed.is_ok(), "{round} must resolve shutdown");
        stopping.await.expect("shutdown did not panic");
    }
}

/// An unregistrable interrupt handler falls back to terminate instead of
/// shutting down immediately, and failing both keeps waiting rather than exiting.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_unregistrable_interrupt_waits_for_terminate_instead_of_exiting() {
    let _guard = signal(SignalKind::interrupt()).expect("SIGINT registers, replacing its default");

    let stopping = tokio::spawn(af_core::signal::stop_on_kinds(
        SignalKind::interrupt(),
        SignalKind::from_raw(SIGKILL),
    ));
    let observed = tokio::time::timeout(PATIENCE, async {
        while !stopping.is_finished() {
            interrupt_self();
            tokio::time::sleep(RETRY).await;
        }
    })
    .await;
    assert!(
        observed.is_ok(),
        "terminate handler must still stop the process when interrupt fails"
    );
    stopping.await.expect("fallback path did not panic");

    let both_failed = tokio::time::timeout(
        Duration::from_millis(50),
        af_core::signal::stop_on_kinds(
            SignalKind::from_raw(SIGKILL),
            SignalKind::from_raw(SIGKILL),
        ),
    )
    .await;
    assert!(
        both_failed.is_err(),
        "failing both handlers must not trigger immediate shutdown"
    );
}
