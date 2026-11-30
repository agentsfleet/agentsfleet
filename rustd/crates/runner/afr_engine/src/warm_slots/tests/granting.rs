//! What the keeper does when the engine will not grant the limits its slots
//! are built to.
#![expect(
    clippy::unwrap_used,
    reason = "a test fails loudly on a fake it cannot build"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use super::fakes::{Counting, isolated};

/// A slot is built to the grant the engine makes of its limits; one the
/// engine refuses builds nothing, is logged under the engine's code with the
/// identifier minted for it, and is tried again until shutdown.
#[tokio::test(start_paused = true)]
async fn a_slot_whose_limits_the_engine_will_not_grant_is_retried_and_logged_until_shutdown() {
    let inner = Arc::new(Counting {
        grant_refusals: AtomicU64::new(u64::MAX),
        ..Counting::default()
    });
    let capture = af_core::test_util::trace::Capture::install();
    let slots = isolated(&inner, 1);
    tokio::time::sleep(Duration::from_secs(5)).await;

    slots.shutdown().await;

    let failures: Vec<_> = capture
        .events()
        .into_iter()
        .filter(|event| event.field("event") == Some("sandbox_warm_slot_failed"))
        .collect();
    assert!(failures.len() >= 3, "retried: {failures:?}");
    assert!(
        failures
            .iter()
            .all(|event| event.field("error_code").is_some()
                && event.field("sandbox_id").is_some()),
        "{failures:?}"
    );
    assert_eq!(inner.started.load(Ordering::SeqCst), 0, "nothing was built");
    assert_eq!(inner.destroyed.load(Ordering::SeqCst), 0);
    assert!(inner.built.lock().unwrap().is_empty());
}
