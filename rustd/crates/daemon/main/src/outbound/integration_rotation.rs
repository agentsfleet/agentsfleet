//! A rotating reply credential is saved in the same workspace grant it came from.

use super::*;
use afd_credential::credential::{Exchanger, Minted, NEVER_EXPIRES};
use afd_credential::secrets::connector::{Connector, Registry};
use afd_db::config::DbRole;
use afd_db::test_util::{OwnedRows, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_vault::{SecretBody, SecretName};
use std::pin::Pin;

#[derive(Debug)]
struct Rotating;

impl Exchanger for Rotating {
    fn exchange<'a>(
        &'a self,
        _connector: &'a dyn Connector,
        _ask: Ask<'a>,
    ) -> Pin<Box<dyn Future<Output = Outcome> + Send + 'a>> {
        Box::pin(async {
            Outcome::Ok(Minted {
                token: String::from("fixture-access").into(),
                expires_at: NEVER_EXPIRES,
                rotated_refresh_token: Some(String::from("replacement").into()),
            })
        })
    }
}

#[tokio::test]
async fn outbound_reply_persists_replacement_before_returning()
-> Result<(), Box<dyn std::error::Error>> {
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
    let body = serde_json::value::RawValue::from_string(
        r#"{"integration":"jira","refresh_token":"posted","cloud_id":"tenant-cloud","connected_at_ms":1}"#.to_owned()
    )?;
    vault
        .create(
            &workspace,
            &SecretName::parse(Provider::Jira.grant_key())?,
            &SecretBody::parse(&body)?,
            af_core::clock::now(),
        )
        .await?;
    let source = BrokerTokens {
        grants: Grants::new(vault.clone(), database, Entropy::new()),
        vault,
        broker: Some(Arc::new(Broker::new(
            Arc::new(Registry::default()),
            Arc::new(Rotating),
        ))),
    };
    assert!(matches!(
        source.resolve(&workspace, Provider::Jira, None).await,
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
