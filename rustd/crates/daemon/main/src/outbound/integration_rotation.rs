//! A rotating reply credential is saved in the same workspace grant it came from.

use super::*;
use afd_credential::credential::{Exchanger, Minted, NEVER_EXPIRES};
use afd_credential::secrets::connector::{Connector, Registry};
use afd_db::config::DbRole;
use afd_db::test_util::{OwnedRows, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_vault::{SecretBody, SecretName};
use std::pin::Pin;
use std::time::Duration;

#[derive(Debug)]
struct ExchangeAnswer(Outcome);

impl Exchanger for ExchangeAnswer {
    fn exchange<'a>(
        &'a self,
        _connector: &'a dyn Connector,
        _ask: Ask<'a>,
    ) -> Pin<Box<dyn Future<Output = Outcome> + Send + 'a>> {
        Box::pin(async { self.0.clone() })
    }
}

async fn workspace_source() -> Result<(Uuid7, BrokerTokens, OwnedRows), Box<dyn std::error::Error>>
{
    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let (tenant, workspace) = (mint_id(), mint_id());
    let mut cleanup = OwnedRows::new(&lane);
    cleanup.record("DELETE FROM identity.workspaces WHERE id = $1", &workspace);
    cleanup.record("DELETE FROM identity.tenants WHERE id = $1", &tenant);
    let mut conn = database.acquire().await?;
    TenantSeed::new(&tenant).insert(&mut *conn).await?;
    WorkspaceSeed::new(&workspace, &tenant)
        .insert(&mut *conn)
        .await?;
    drop(conn);
    let vault = Vault::new(
        database.clone(),
        Arc::new(af_crypto::secret::Kek::from_bytes([7; 32])),
        Entropy::new(),
    );
    let source = BrokerTokens {
        grants: Grants::new(vault.clone(), database, Entropy::new()),
        vault,
        broker: None,
    };
    Ok((workspace, source, cleanup))
}

fn broker(answer: Outcome) -> Arc<Broker> {
    Arc::new(Broker::new(
        Arc::new(Registry::default()),
        Arc::new(ExchangeAnswer(answer)),
    ))
}

async fn grant(
    source: &BrokerTokens,
    workspace: &Uuid7,
    provider: Provider,
    raw: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let body = serde_json::value::RawValue::from_string(raw.to_owned())?;
    source
        .vault
        .create(
            workspace,
            &SecretName::parse(provider.grant_key())?,
            &SecretBody::parse(&body)?,
            af_core::clock::now(),
        )
        .await?;
    Ok(())
}

#[tokio::test]
async fn outbound_reply_persists_replacement_before_returning()
-> Result<(), Box<dyn std::error::Error>> {
    let (workspace, mut source, mut cleanup) = workspace_source().await?;
    grant(&source, &workspace, Provider::Jira,
        r#"{"integration":"jira","refresh_token":"posted","cloud_id":"tenant-cloud","connected_at_ms":1}"#).await?;
    source.broker = Some(broker(Outcome::Ok(Minted {
        token: String::from("fixture-access").into(),
        expires_at: NEVER_EXPIRES,
        rotated_refresh_token: Some(String::from("replacement").into()),
    })));
    assert!(matches!(
        source
            .resolve(&workspace, Provider::Jira, Some("acme/demo"))
            .await,
        TokenLookup::Ready(_)
    ));
    let saved = source
        .grants
        .grant_handle(&workspace, Provider::Jira)
        .await?
        .ok_or("missing stored grant")?;
    assert_eq!(saved.field("refresh_token"), Some("replacement"));
    assert_eq!(saved.field("cloud_id"), Some("tenant-cloud"));
    cleanup.finish().await?;
    Ok(())
}

#[tokio::test]
async fn reply_token_lookup_distinguishes_disconnected_accounts_from_retryable_exchanges()
-> Result<(), Box<dyn std::error::Error>> {
    let (workspace, mut source, mut cleanup) = workspace_source().await?;
    assert!(matches!(
        source.resolve(&workspace, Provider::Linear, None).await,
        TokenLookup::Permanent("connector_grant_missing")
    ));
    grant(
        &source,
        &workspace,
        Provider::Linear,
        r#"{"integration":"linear","refresh_token":"posted"}"#,
    )
    .await?;
    assert!(matches!(
        source.resolve(&workspace, Provider::Linear, None).await,
        TokenLookup::Permanent("connector_broker_unavailable")
    ));
    for (outcome, reason) in [
        (
            Outcome::MintFailed(Retry::Permanent),
            "connector_mint_permanent",
        ),
        (Outcome::ReconnectRequired, "connector_reconnect_required"),
        (Outcome::Unconfigured, "connector_unconfigured"),
        (Outcome::UnknownIntegration, "connector_unknown_integration"),
    ] {
        source.broker = Some(broker(outcome));
        let reply = source.resolve(&workspace, Provider::Linear, None).await;
        assert!(
            matches!(reply, TokenLookup::Permanent(actual) if actual == reason),
            "{reply:?}"
        );
    }
    source.broker = Some(broker(Outcome::MintFailed(Retry::Transient)));
    assert!(matches!(
        source.resolve(&workspace, Provider::Linear, None).await,
        TokenLookup::Retryable("connector_mint_retry")
    ));
    grant(&source, &workspace, Provider::Zoho,
        r#"{"integration":"zoho","access_token":"direct","org_id":"my-org","api_domain":"https://desk.zoho.eu"}"#).await?;
    let TokenLookup::Ready(auth) = source.resolve(&workspace, Provider::Zoho, None).await else {
        return Err("a direct regional grant requires no exchange".into());
    };
    assert_eq!(auth.token.expose(), "direct");
    assert_eq!(auth.org_id.as_deref(), Some("my-org"));
    assert_eq!(auth.api_base.as_deref(), Some("https://desk.zoho.eu"));

    // Unreachable vault during refresh-token rotation still returns the minted token cleanly.
    let dead_env = af_core::env::MapEnv::from_pairs([
        (DbRole::Api.url_knob(), "postgres://127.0.0.1:1/none"),
        ("DB_ACQUIRE_TIMEOUT_MS", "50"),
    ]);
    let dead_pool = afd_db::config::PoolConfig::resolve(&dead_env, DbRole::Api)?;
    let dead_db = Db::unreachable(&dead_pool);
    let dead_vault = Vault::new(
        dead_db.clone(),
        Arc::new(af_crypto::secret::Kek::from_bytes([7; 32])),
        Entropy::new(),
    );
    let dead_grants = BrokerTokens {
        grants: Grants::new(dead_vault.clone(), dead_db, Entropy::new()),
        vault: dead_vault.clone(),
        broker: None,
    };
    assert!(matches!(
        dead_grants
            .resolve(&workspace, Provider::Linear, None)
            .await,
        TokenLookup::Retryable("connector_grant_load_failed")
    ));
    let mut split = BrokerTokens {
        grants: source.grants,
        vault: dead_vault,
        broker: Some(broker(Outcome::Ok(Minted {
            token: String::from("rotated-token").into(),
            expires_at: NEVER_EXPIRES,
            rotated_refresh_token: Some(String::from("new-refresh").into()),
        }))),
    };
    assert!(matches!(
        split.resolve(&workspace, Provider::Linear, None).await,
        TokenLookup::Ready(_)
    ));
    let _ = &mut split;
    cleanup.finish().await?;
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "integration test binds loopback Jira refresh fixture"
)]
async fn integration_jira_webhook_refresh_extends_stale_installs_and_loop_exits_cleanly()
-> Result<(), Box<dyn std::error::Error>> {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::{Json, Router, routing::put};
    use serde_json::{Value, json};
    use tokio_util::sync::CancellationToken;

    let (workspace, mut source, mut cleanup) = workspace_source().await?;
    let cloud = format!("jira-refresh-{}", mint_id());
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
            external_account_id: cloud.clone(),
            claim: afd_connector::InstallClaim::Repoint,
            metadata,
        }),
    };
    let stale_ts = af_core::clock::now() - jiff::SignedDuration::from_secs(20 * 24 * 3600);
    source
        .grants
        .land(&workspace, Provider::Jira, &seeded, stale_ts)
        .await?;
    source.broker = Some(broker(Outcome::Ok(Minted {
        token: String::from("jira-refresh-access").into(),
        expires_at: NEVER_EXPIRES,
        rotated_refresh_token: None,
    })));

    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    let app = Router::new().route(
        &format!("/ex/jira/{cloud}/rest/api/3/webhook/refresh"),
        put(move |Json(body): Json<Value>| {
            let seen = Arc::clone(&seen);
            async move {
                assert_eq!(body.get("webhookIds"), Some(&json!([42])));
                seen.fetch_add(1, Ordering::SeqCst);
                Json(json!({ "expirationDate": "2027-01-20T00:00:00Z" }))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let client = reqwest::Client::builder().no_proxy().build()?;

    let now = af_core::clock::now();
    // `upsert_install.sql` stamps `updated_at = now()` in Postgres; advance the
    // sweep clock 16 days ahead so the freshly seeded install falls past the
    // 15-day renewal cutoff.
    let future_sweep = now + jiff::SignedDuration::from_secs(16 * 24 * 3600);
    let refreshed = webhook_refresh::refresh_due_webhooks(
        &source.grants,
        &source,
        &client,
        Some(&origin),
        future_sweep,
    )
    .await;
    assert_eq!(refreshed, 1);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Second pass at real current time sees updated_at = now() > cutoff and skips.
    let second =
        webhook_refresh::refresh_due_webhooks(&source.grants, &source, &client, Some(&origin), now)
            .await;
    assert_eq!(second, 0);

    let dead_grants = unreachable_grants()?;
    assert_eq!(
        webhook_refresh::refresh_due_webhooks(&dead_grants, &source, &client, Some(&origin), now)
            .await,
        0
    );

    // Background loop ticks on schedule and honours CancellationToken cleanly.
    let tick_shutdown = CancellationToken::new();
    let cancel_soon = tick_shutdown.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(15)).await;
        cancel_soon.cancel();
    });
    webhook_refresh::run_refresh_loop_with(
        Duration::from_millis(5),
        source.grants.clone(),
        source.clone(),
        client.clone(),
        tick_shutdown,
    )
    .await;

    let shutdown = CancellationToken::new();
    shutdown.cancel();
    webhook_refresh::run_refresh_loop(source.grants.clone(), source, client, shutdown).await;

    server.abort();
    cleanup.finish().await?;
    Ok(())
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
