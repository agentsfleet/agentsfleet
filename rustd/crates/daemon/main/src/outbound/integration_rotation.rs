//! A rotating reply credential is saved in the same workspace grant it came from.

use super::*;
use afd_credential::credential::{Exchanger, Minted, NEVER_EXPIRES};
use afd_credential::secrets::connector::{Connector, Registry};
use afd_db::config::DbRole;
use afd_db::test_util::{OwnedRows, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_vault::{SecretBody, SecretName};
use std::pin::Pin;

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

pub(super) async fn workspace_source()
-> Result<(Uuid7, BrokerTokens, OwnedRows), Box<dyn std::error::Error>> {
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
        restrictions: AccessRestrictions::new(database.clone(), Entropy::new()),
        grants: Grants::new(vault.clone(), database, Entropy::new()),
        vault,
        broker: None,
    };
    Ok((workspace, source, cleanup))
}

pub(super) fn broker(answer: Outcome) -> Arc<Broker> {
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
            &SecretBody::parse(&body, afd_vault::Kind::Connection)?,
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
        edits_workflows: false,
    })));
    assert!(matches!(
        source.resolve(&workspace, None, Provider::Jira).await,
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
        source.resolve(&workspace, None, Provider::Linear).await,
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
        source.resolve(&workspace, None, Provider::Linear).await,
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
        let reply = source.resolve(&workspace, None, Provider::Linear).await;
        assert!(
            matches!(reply, TokenLookup::Permanent(actual) if actual == reason),
            "{reply:?}"
        );
    }
    source.broker = Some(broker(Outcome::MintFailed(Retry::Transient)));
    assert!(matches!(
        source.resolve(&workspace, None, Provider::Linear).await,
        TokenLookup::Retryable("connector_mint_retry")
    ));
    grant(&source, &workspace, Provider::Zoho,
        r#"{"integration":"zoho","access_token":"direct","org_id":"my-org","api_domain":"https://desk.zoho.eu"}"#).await?;
    let TokenLookup::Ready(auth) = source.resolve(&workspace, None, Provider::Zoho).await else {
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
        restrictions: AccessRestrictions::new(dead_db.clone(), Entropy::new()),
        grants: Grants::new(dead_vault.clone(), dead_db, Entropy::new()),
        vault: dead_vault.clone(),
        broker: None,
    };
    assert!(matches!(
        dead_grants
            .resolve(&workspace, None, Provider::Linear)
            .await,
        TokenLookup::Retryable("connector_grant_load_failed")
    ));
    let mut split = BrokerTokens {
        restrictions: source.restrictions,
        grants: source.grants,
        vault: dead_vault,
        broker: Some(broker(Outcome::Ok(Minted {
            token: String::from("rotated-token").into(),
            expires_at: NEVER_EXPIRES,
            rotated_refresh_token: Some(String::from("new-refresh").into()),
            edits_workflows: false,
        }))),
    };
    assert!(matches!(
        split.resolve(&workspace, None, Provider::Linear).await,
        TokenLookup::Ready(_)
    ));
    let _ = &mut split;
    cleanup.finish().await?;
    Ok(())
}

#[tokio::test]
async fn fleet_access_restriction_blocks_outbound_token_resolution()
-> Result<(), Box<dyn std::error::Error>> {
    let (workspace, source, mut cleanup) = workspace_source().await?;
    grant(
        &source,
        &workspace,
        Provider::Zoho,
        r#"{"integration":"zoho","access_token":"direct","org_id":"my-org","api_domain":"https://desk.zoho.eu"}"#,
    )
    .await?;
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
        restrictions: AccessRestrictions::new(dead_db.clone(), Entropy::new()),
        grants: Grants::new(dead_vault.clone(), dead_db, Entropy::new()),
        vault: dead_vault,
        broker: None,
    };
    let (r_tenant, r_workspace, fleet) = (mint_id(), mint_id(), mint_id());
    cleanup.record(
        "DELETE FROM identity.workspaces WHERE id = $1",
        &r_workspace,
    );
    cleanup.record("DELETE FROM identity.tenants WHERE id = $1", &r_tenant);
    assert!(matches!(
        dead_grants
            .resolve(&workspace, Some(&fleet), Provider::GitHub)
            .await,
        TokenLookup::Retryable("fleet_restriction_check_failed")
    ));
    let lane_db = TestDatabase::shared().open(DbRole::Api, &[]).await;
    let mut conn = lane_db.acquire().await?;
    TenantSeed::new(&r_tenant).insert(&mut *conn).await?;
    WorkspaceSeed::new(&r_workspace, &r_tenant)
        .insert(&mut *conn)
        .await?;
    afd_db::test_util::FleetSeed::new(&fleet, &r_workspace, &r_tenant, "restricted-outbound")
        .insert(&mut *conn)
        .await?;
    afd_db::test_util::AccessRestrictionSeed::new(&fleet, "vault", "github")
        .at(af_core::clock::now())
        .insert(&mut *conn)
        .await?;
    drop(conn);
    assert!(matches!(
        source
            .resolve(&workspace, Some(&fleet), Provider::GitHub)
            .await,
        TokenLookup::Permanent("fleet_access_restricted")
    ));
    assert!(matches!(
        source
            .resolve(&workspace, Some(&fleet), Provider::Zoho)
            .await,
        TokenLookup::Ready(_)
    ));
    cleanup.finish().await?;
    Ok(())
}
