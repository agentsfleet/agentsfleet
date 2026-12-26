//! Integration tests for provider-agnostic dynamic webhook TTL renewal.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use af_core::clock::{FixedClock, after};
use afd_credential::credential::{Minted, NEVER_EXPIRES};
use afd_db::config::DbRole;
use afd_db::test_util::mint_id;
use axum::{Json, Router, routing::put};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::integration_rotation::{broker, workspace_source};
use super::*;

async fn seed_jira_install(
    source: &BrokerTokens,
    workspace: &Uuid7,
    cloud: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut handle = serde_json::Map::new();
    handle.insert("integration".into(), json!("jira"));
    handle.insert("refresh_token".into(), json!("rt"));
    handle.insert("cloud_id".into(), json!(cloud));
    let mut metadata = serde_json::Map::new();
    metadata.insert("webhook_id".into(), json!("42"));
    let seeded = afd_connector::Grant {
        external_person_id: None,
        handle,
        install: Some(afd_connector::Install {
            external_account_id: cloud.to_owned(),
            claim: afd_connector::InstallClaim::Repoint,
            metadata,
        }),
    };
    source
        .grants
        .land(workspace, Provider::Jira, &seeded, af_core::clock::now())
        .await?;
    Ok(())
}

async fn spawn_jira_refresh_fixture(
    cloud: &str,
) -> Result<
    (
        String,
        Arc<AtomicUsize>,
        tokio::task::JoinHandle<std::io::Result<()>>,
    ),
    Box<dyn std::error::Error>,
> {
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    let app = Router::new().route(
        &format!("/ex/jira/{cloud}/rest/api/3/webhook/refresh"),
        put(move |Json(body): Json<Value>| {
            let seen = Arc::clone(&seen);
            async move {
                assert_eq!(body.get("webhookIds"), Some(&json!([42])));
                tokio::time::sleep(Duration::from_millis(80)).await;
                seen.fetch_add(1, Ordering::SeqCst);
                Json(json!({ "expirationDate": 1_783_240_789_146_i64 }))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    Ok((origin, calls, server))
}

fn unreachable_grants() -> Result<Grants, Box<dyn std::error::Error>> {
    let env = af_core::env::MapEnv::from_pairs([
        (DbRole::Api.url_knob(), "postgres://127.0.0.1:1/none"),
        ("DB_ACQUIRE_TIMEOUT_MS", "50"),
    ]);
    let pool = afd_db::config::PoolConfig::resolve(&env, DbRole::Api)?;
    let db = Db::unreachable(&pool);
    let vault = Vault::new(
        db.clone(),
        Arc::new(af_crypto::secret::Kek::from_bytes([7; 32])),
        Entropy::new(),
    );
    Ok(Grants::new(vault, db, Entropy::new()))
}

static SWEEP_MUTEX: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn sweep_once(
    source: &BrokerTokens,
    client: &reqwest::Client,
    origin: Option<&str>,
    at: jiff::Timestamp,
    shutdown: &CancellationToken,
) -> usize {
    webhook_refresh::refresh_due_webhooks(&source.grants, source, client, origin, at, shutdown)
        .await
}

#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "integration test builds direct loopback client"
)]
async fn integration_jira_webhook_refresh_extends_stale_installs_and_honours_lease()
-> Result<(), Box<dyn std::error::Error>> {
    let _lane = SWEEP_MUTEX.lock().await;
    let (workspace, mut source, mut cleanup) = workspace_source().await?;
    let cloud = format!("jira-refresh-{}", mint_id());
    seed_jira_install(&source, &workspace, &cloud).await?;
    let (origin, calls, server) = spawn_jira_refresh_fixture(&cloud).await?;
    let client = reqwest::Client::builder().no_proxy().build()?;
    let active = CancellationToken::new();
    let now = af_core::clock::now();
    let future = now + jiff::SignedDuration::from_secs(16 * 24 * 3600);

    // Without a broker, token resolve skips cleanly; metadata lease delays retry by 1h.
    assert_eq!(
        sweep_once(&source, &client, Some(&origin), future, &active).await,
        0
    );

    // Next sweep 2h later with unreachable vendor returns false without bumping updated_at.
    source.broker = Some(broker(Outcome::Ok(Minted {
        token: String::from("jira-refresh-access").into(),
        expires_at: NEVER_EXPIRES,
        rotated_refresh_token: None,
        edits_workflows: false,
    })));
    let failed_sweep = future + jiff::SignedDuration::from_hours(2);
    let unreachable = Some("http://127.0.0.1:1");
    assert_eq!(
        sweep_once(&source, &client, unreachable, failed_sweep, &active).await,
        0
    );

    // After lease expires again (4h), live vendor extends the webhook and stamps updated_at = now().
    let retry_sweep = failed_sweep + jiff::SignedDuration::from_hours(2);
    assert_eq!(
        sweep_once(&source, &client, Some(&origin), retry_sweep, &active).await,
        1
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        sweep_once(&source, &client, Some(&origin), now, &active).await,
        0
    );
    server.abort();
    cleanup.finish().await?;
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "integration test builds direct loopback client"
)]
async fn integration_jira_webhook_refresh_concurrent_claimers_win_once()
-> Result<(), Box<dyn std::error::Error>> {
    let _lane = SWEEP_MUTEX.lock().await;
    let (workspace, mut source, mut cleanup) = workspace_source().await?;
    let cloud = format!("jira-race-{}", mint_id());
    seed_jira_install(&source, &workspace, &cloud).await?;
    source.broker = Some(broker(Outcome::Ok(Minted {
        token: String::from("jira-race-access").into(),
        expires_at: NEVER_EXPIRES,
        rotated_refresh_token: None,
        edits_workflows: false,
    })));
    let (origin, calls, server) = spawn_jira_refresh_fixture(&cloud).await?;
    let client = reqwest::Client::builder().no_proxy().build()?;
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let future = af_core::clock::now() + jiff::SignedDuration::from_secs(16 * 24 * 3600);

    let spawn_replica =
        |src: BrokerTokens, cli: reqwest::Client, orig: String, b: Arc<tokio::sync::Barrier>| {
            tokio::spawn(async move {
                b.wait().await;
                sweep_once(&src, &cli, Some(&orig), future, &CancellationToken::new()).await
            })
        };
    let a = spawn_replica(
        source.clone(),
        client.clone(),
        origin.clone(),
        Arc::clone(&barrier),
    );
    let b = spawn_replica(source, client, origin, barrier);
    assert_eq!(a.await? + b.await?, 1);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    server.abort();
    cleanup.finish().await?;
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "integration test builds direct loopback client"
)]
async fn integration_jira_webhook_refresh_handles_unreachable_db_and_shutdown()
-> Result<(), Box<dyn std::error::Error>> {
    let (_, source, mut cleanup) = workspace_source().await?;
    let client = reqwest::Client::builder().no_proxy().build()?;
    let now = af_core::clock::now();
    let active = CancellationToken::new();
    let dead_grants = unreachable_grants()?;
    assert_eq!(
        webhook_refresh::refresh_due_webhooks(&dead_grants, &source, &client, None, now, &active)
            .await,
        0
    );

    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert_eq!(
        webhook_refresh::refresh_due_webhooks(
            &source.grants,
            &source,
            &client,
            None,
            now,
            &cancelled
        )
        .await,
        0
    );

    assert_eq!(
        webhook_refresh::next_wait(&dead_grants, now).await,
        Some(Duration::from_hours(1)),
        "a read that failed is tried again, not taken for nothing due"
    );
    webhook_refresh::run_refresh_loop(
        dead_grants,
        source,
        client,
        None,
        FixedClock::at(now),
        cancelled,
    )
    .await;
    cleanup.finish().await?;
    Ok(())
}

// Value: protects=a Jira webhook is renewed before Jira drops it, however long
// the daemon has run, and an idle daemon asks Postgres nothing meanwhile;
// fails_when=the loop wakes by a clock of its own, or sleeps past a webhook that
// is due; seam=the loop over live installs and a loopback vendor.
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "integration test builds direct loopback client"
)]
async fn integration_jira_webhook_refresh_sleeps_until_a_webhook_is_due()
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

#[derive(Debug)]
struct StaticTokenSource;

impl TokenSource for StaticTokenSource {
    fn resolve(
        &self,
        _workspace: &Uuid7,
        _fleet: Option<&Uuid7>,
        _provider: Provider,
    ) -> impl Future<Output = TokenLookup> + Send {
        std::future::ready(TokenLookup::Ready(OutboundAuth {
            token: SecretString::new("static-tok".to_owned()),
            cloud_id: None,
            org_id: None,
            api_base: None,
        }))
    }
}

async fn spawn_cancelling_refresh_fixture(
    shutdown: CancellationToken,
) -> Result<(String, tokio::task::JoinHandle<std::io::Result<()>>), Box<dyn std::error::Error>> {
    let app = Router::new().route(
        "/ex/jira/{cloud}/rest/api/3/webhook/refresh",
        put(move || {
            let cancel = shutdown.clone();
            async move {
                cancel.cancel();
                Json(json!({ "expirationDate": 1_783_240_789_146_i64 }))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", listener.local_addr()?);
    Ok((
        origin,
        tokio::spawn(async move { axum::serve(listener, app).await }),
    ))
}

#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "integration test builds direct loopback client"
)]
async fn integration_jira_webhook_refresh_covers_stamp_fault_missing_refresher_and_mid_batch_cancel()
-> Result<(), Box<dyn std::error::Error>> {
    let _lane = SWEEP_MUTEX.lock().await;
    let (ws_a, src_a, mut cleanup_a) = workspace_source().await?;
    let (ws_b, src_b, mut cleanup_b) = workspace_source().await?;
    let (cloud_a, cloud_b) = (
        format!("jira-c1-{}", mint_id()),
        format!("jira-c2-{}", mint_id()),
    );
    seed_jira_install(&src_a, &ws_a, &cloud_a).await?;
    seed_jira_install(&src_b, &ws_b, &cloud_b).await?;
    let shutdown = CancellationToken::new();
    let (origin, server) = spawn_cancelling_refresh_fixture(shutdown.clone()).await?;
    let client = reqwest::Client::builder().no_proxy().build()?;
    let dead_grants = unreachable_grants()?;
    let row = afd_connector::StaleWebhook {
        workspace_id: ws_a,
        external_account_id: cloud_a,
        webhook_id: "42".into(),
    };
    let ctx = webhook_refresh::RefreshCtx {
        grants: &dead_grants,
        tokens: &StaticTokenSource,
        client: &client,
        pinned: Some(&origin),
        shutdown: &CancellationToken::new(),
    };
    let future = af_core::clock::now() + jiff::SignedDuration::from_secs(16 * 24 * 3600);
    assert_eq!(
        webhook_refresh::refresh_due_webhooks(
            &src_a.grants,
            &StaticTokenSource,
            &client,
            Some(&origin),
            future,
            &shutdown,
        )
        .await,
        1
    );
    assert!(!webhook_refresh::refresh_one_webhook(&ctx, Provider::Linear, &row).await);
    assert!(!webhook_refresh::refresh_one_webhook(&ctx, Provider::Jira, &row).await);
    server.abort();
    cleanup_b.finish().await?;
    cleanup_a.finish().await?;
    Ok(())
}
