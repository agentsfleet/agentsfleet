//! When the renewal loop wakes: at the time a webhook is due, not before.

use std::sync::atomic::Ordering;
use std::time::Duration;

use af_core::clock::{FixedClock, after};
use afd_credential::credential::{Minted, NEVER_EXPIRES};
use afd_db::test_util::mint_id;
use tokio_util::sync::CancellationToken;

use super::test_integration_rotation::{broker, workspace_source};
use super::test_integration_webhook_refresh::{
    SWEEP_MUTEX, seed_jira_install, spawn_jira_refresh_fixture,
};
use super::*;

// Value: protects=a Jira webhook is renewed before Jira drops it, however long
// the daemon has run, and an idle daemon asks Postgres nothing meanwhile;
// fails_when=the loop wakes by a clock of its own, or sleeps past a webhook that
// is due; seam=the loop over live installs and a loopback vendor.
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "integration test builds direct loopback client"
)]
async fn test_integration_jira_webhook_refresh_sleeps_until_a_webhook_is_due()
-> Result<(), Box<dyn std::error::Error>> {
    let _lane = SWEEP_MUTEX.lock().await;
    let (workspace, mut source, mut cleanup) = workspace_source().await?;
    let cloud = format!("jira-due-{}", mint_id());
    seed_jira_install(&source, &workspace, &cloud).await?;
    source.broker = Some(broker(Outcome::Ok(Minted {
        token: String::from("jira-due-access").into(),
        expires_at: NEVER_EXPIRES,
        rotated_refresh_token: None,
        edits_workflows: false,
    })));
    let (origin, calls, server) = spawn_jira_refresh_fixture(&cloud).await?;
    let day = Duration::from_hours(24);

    // Five days after it was made it is due in ten.
    let made = af_core::clock::now();
    let wait = webhook_refresh::next_wait(&source.grants, after(made, day * 5)).await;
    let wait = wait.ok_or("Jira webhooks expire")?;
    assert!(wait > day * 9 && wait <= day * 10, "{wait:?}");

    // Twenty days after, it is due at once.
    let shutdown = CancellationToken::new();
    let renewing = tokio::spawn(webhook_refresh::run_refresh_loop(
        source.grants.clone(),
        source.clone(),
        reqwest::Client::builder().no_proxy().build()?,
        Some(origin),
        FixedClock::at(after(made, day * 20)),
        shutdown.clone(),
    ));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while calls.load(Ordering::SeqCst) == 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "it was never renewed"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    shutdown.cancel();
    renewing.await?;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    server.abort();
    cleanup.finish().await?;
    Ok(())
}
