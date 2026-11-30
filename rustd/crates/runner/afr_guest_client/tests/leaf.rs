//! What the client asks of an agent that holds no tenant leaf: whether its
//! calls and files are idle, what its leaf refused, and the freezes a leaf
//! would answer. A suite's agent has none, so each answer is the bare one.

#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use afr_guest_client::GuestAgent as _;

use crate::support::{INVALID_PARAMS, refused_with, start};

#[tokio::test]
async fn a_bare_agent_is_idle_and_has_refused_no_fork() {
    let harness = start().await;

    let calls = harness.client.calls_idle().await.unwrap();
    let files = harness.client.recovery_idle().await.unwrap();
    let refused = harness.client.pids_refused().await.unwrap();

    assert!(calls && files, "no call runs and no leaf holds a process");
    assert_eq!(refused, 0, "a bare agent caps nothing");
}

#[tokio::test]
async fn an_agent_with_no_leaf_refuses_a_freeze_and_a_thaw_and_a_release_of_no_quiesce() {
    let harness = start().await;

    let frozen = harness.client.freeze_tenant().await.unwrap_err();
    let thawed = harness.client.thaw_tenant().await.unwrap_err();
    let released = harness.client.quiesce_release(1, None).await.unwrap_err();

    assert!(frozen.is_no_tenant_leaf(), "{frozen}");
    assert!(thawed.is_no_tenant_leaf(), "{thawed}");
    assert!(refused_with(&released, INVALID_PARAMS), "{released}");
}
