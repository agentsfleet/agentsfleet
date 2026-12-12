//! Behavioral tests for `ServingPlane::on_user_deleted` cache eviction and
//! `timers::spawn` boot-retry fallback under an unreachable datastore.
#![expect(
    clippy::expect_used,
    reason = "test module: an unmet precondition should fail the test loudly"
)]

use std::sync::Arc;
use std::sync::atomic::Ordering;

use afd_api_ingress::services::IngressPlane;
use afd_auth::api_key::ApiKeyVerifier as _;
use afd_auth::capability::CapabilitySource as _;
use afd_auth::credential::Presented;
use afd_auth::principal::Subject;

use super::tests::plane;
use crate::identity::test_stub::{IdentityStubState, spawn_identity_stub, stub_identity_config};

#[tokio::test]
async fn user_deleted_evicts_both_configured_caches() {
    let state = Arc::new(IdentityStubState::default());
    let (base, stub_task) = spawn_identity_stub(Arc::clone(&state), "user_plane_evict").await;
    let resolved = crate::identity::resolve(
        &stub_identity_config(base),
        crate::identity::Timing::default(),
    );
    let mut plane = plane();
    plane.capabilities = resolved.capabilities;
    plane.api_keys = resolved.api_keys;

    let subject = Subject::new("user_plane_evict").expect("subject");
    let presented = Presented::new("ak_plane_secret").expect("presented");
    let _ = plane
        .capabilities
        .capabilities(&subject)
        .await
        .expect("cap 1");
    let _ = plane
        .api_keys
        .verify_api_key(&presented)
        .await
        .expect("key 1");
    assert_eq!(state.capability_hits.load(Ordering::SeqCst), 1);
    assert_eq!(state.verify_hits.load(Ordering::SeqCst), 1);

    IngressPlane::on_user_deleted(&plane, &subject).await;

    let _ = plane
        .capabilities
        .capabilities(&subject)
        .await
        .expect("cap 2");
    let _ = plane
        .api_keys
        .verify_api_key(&presented)
        .await
        .expect("key 2");
    assert_eq!(state.capability_hits.load(Ordering::SeqCst), 2);
    assert_eq!(state.verify_hits.load(Ordering::SeqCst), 2);
    stub_task.abort();
}

#[tokio::test]
async fn timers_spawn_retries_boot_arms_when_db_is_offline() {
    let plane = plane();
    let (bus, _server) = afd_bus::test_util::detached().expect("detached bus");
    let mut supervisor = crate::supervisor::Supervisor::new();
    crate::timers::spawn(
        &mut supervisor,
        &afd_db::test_util::unreachable_db(),
        bus,
        &plane,
    )
    .await
    .expect("spawn timers with offline db");
    let mut report = supervisor.shutdown().await;
    assert!(report.is_clean(), "expected clean shutdown, got {report:?}");
    report.joined.sort_unstable();
    assert_eq!(
        report.joined,
        vec![
            "cron:timers",
            "cron:timers:boot-approval-sweep",
            "cron:timers:boot-expiry-reaper",
        ]
    );
}
