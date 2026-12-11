//! Admin workspace vault loading for `posthog-analytics`.

use std::sync::Arc;

use af_core::test_util::trace::Capture;
use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use afd_db::config::DbRole;
use afd_db::test_util::{TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_vault::{SecretBody, SecretName, Vault};
use agentsfleetd::serve::{POSTHOG_VAULT_BAG_NAME, open_analytics};
use agentsfleetd::test_util::install_subscriber;

use super::GOOD_KEK;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_posthog_analytics_loads_from_admin_vault() {
    install_subscriber();
    let lane = TestDatabase::create().await;
    let owner = lane.open(DbRole::Migrator, &[]).await;
    afd_db::migrate::Migrator::new()
        .run(&owner)
        .await
        .expect("migrate isolated db");
    let (tenant_id, admin_ws) = (mint_id(), mint_id());
    let mut conn = owner.acquire().await.expect("owner conn");
    TenantSeed::new(&tenant_id)
        .insert(&mut *conn)
        .await
        .expect("seed tenant");
    WorkspaceSeed::new(&admin_ws, &tenant_id)
        .insert(&mut *conn)
        .await
        .expect("seed admin workspace");
    drop(conn);

    let db = lane.open(DbRole::Api, &[]).await;
    let kek = Arc::new(Kek::from_hex(GOOD_KEK).expect("good kek"));
    let vault = Vault::new(db.clone(), kek, Entropy::new());
    let bag_name = SecretName::parse(POSTHOG_VAULT_BAG_NAME).expect("valid bag name");

    let absent = open_analytics(&vault, Some(&admin_ws), None).await;
    assert!(!absent.is_reporting());

    let bad_raw = serde_json::value::RawValue::from_string(
        r#"{"wrong_key":"super-secret-do-not-log"}"#.to_owned(),
    )
    .expect("raw json");
    let bad_body = SecretBody::parse(&bad_raw).expect("body");
    vault
        .create(&admin_ws, &bag_name, &bad_body, af_core::clock::now())
        .await
        .expect("store malformed bag");
    let capture = Capture::install();
    let malformed = open_analytics(&vault, Some(&admin_ws), None).await;
    assert!(!malformed.is_reporting());
    let warn = capture.only("posthog_analytics_bag_unusable");
    assert!(
        !format!("{warn:?}").contains("super-secret-do-not-log"),
        "warn log must never leak bag contents"
    );

    let good_raw = serde_json::value::RawValue::from_string(
        r#"{"api_key":"phc_vault_fixture_key"}"#.to_owned(),
    )
    .expect("raw json");
    let good_body = SecretBody::parse(&good_raw).expect("good body");
    vault
        .replace(&admin_ws, &bag_name, &good_body)
        .await
        .expect("replace valid bag");
    let live = open_analytics(&vault, Some(&admin_ws), Some("https://events.fixture.test")).await;
    assert!(live.is_reporting());
    live.flush().await;

    db.close().await;
    owner.close().await;
    lane.cleanup().await;
}
