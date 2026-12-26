//! Admin workspace vault loading for `analytics-posthog`.

use std::sync::Arc;

use af_core::test_util::trace::Capture;
use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use afd_db::config::DbRole;
use afd_db::test_util::{TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_vault::platform::ANALYTICS_POSTHOG;
use afd_vault::{Kind, SecretBody, SecretName, Vault};
use agentsfleetd::serve::open_analytics;
use agentsfleetd::test_util::install_subscriber;

use super::GOOD_KEK;

async fn seed_admin_workspace(owner: &afd_db::Db) -> af_core::id::Uuid7 {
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
    admin_ws
}

fn secret_body(json_text: &str) -> SecretBody {
    let raw = serde_json::value::RawValue::from_string(json_text.to_owned()).expect("raw json");
    SecretBody::parse(&raw, Kind::PlatformKey).expect("body")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_posthog_analytics_loads_from_admin_vault() {
    install_subscriber();
    let lane = TestDatabase::create().await;
    let owner = lane.open(DbRole::Migrator, &[]).await;
    afd_db::migrate::Migrator::new()
        .run(&owner)
        .await
        .expect("migrate isolated db");
    let admin_ws = seed_admin_workspace(&owner).await;

    let db = lane.open(DbRole::Api, &[]).await;
    let kek = Arc::new(Kek::from_hex(GOOD_KEK).expect("good kek"));
    let vault = Vault::new(db.clone(), kek, Entropy::new());
    let bag_name = SecretName::parse(ANALYTICS_POSTHOG).expect("valid bag name");

    assert!(
        !open_analytics(&vault, Some(&admin_ws), None)
            .await
            .is_reporting()
    );

    let bad_body = secret_body(r#"{"wrong_key":"super-secret-do-not-log"}"#);
    vault
        .create(&admin_ws, &bag_name, &bad_body, af_core::clock::now())
        .await
        .expect("bad bag");
    let capture = Capture::install();
    assert!(
        !open_analytics(&vault, Some(&admin_ws), None)
            .await
            .is_reporting()
    );
    let warn = capture.only("posthog_analytics_bag_unusable");
    assert!(!format!("{warn:?}").contains("super-secret-do-not-log"));

    let good_body = secret_body(r#"{"api_key":"phc_vault_fixture_key"}"#);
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
