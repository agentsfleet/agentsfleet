//! A connect nonce in Postgres spends once, and an expired one never.
//!
//! Named `integration_*` so the unit lane compiles and lints this without
//! datastores; `make test-integration` is the lane that runs it.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::sync::Arc;

use af_crypto::entropy::Entropy;
use afd_connector::provider::Provider;
use afd_connector::state::nonce;
use afd_db::config::DbRole;
use afd_db::test_util::TestDatabase;
use tokio::sync::Barrier;

const SPENDERS: usize = 100;

#[tokio::test]
async fn nonce_spends_once_under_contention() {
    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let entropy = Entropy::new();
    let fresh = nonce::mint(&entropy).expect("the host has entropy");
    nonce::remember(
        &database,
        Provider::Jira,
        &fresh,
        afd_connector::Timing::default().state_ttl,
    )
    .await
    .expect("the nonce is remembered");

    let barrier = Arc::new(Barrier::new(SPENDERS));
    let mut spenders = Vec::new();
    for _ in 0..SPENDERS {
        let (database, barrier, fresh) = (database.clone(), Arc::clone(&barrier), fresh.clone());
        spenders.push(tokio::spawn(async move {
            barrier.wait().await;
            nonce::consume(&database, Provider::Jira, &fresh).await
        }));
    }
    let mut won = 0;
    for spender in spenders {
        if spender
            .await
            .expect("a spender ran")
            .expect("the store answered")
        {
            won += 1;
        }
    }

    assert_eq!(won, 1, "exactly one callback spends the nonce");
    assert!(
        !nonce::consume(&database, Provider::Jira, &fresh)
            .await
            .expect("the store answered"),
        "a spent nonce stays spent"
    );
}

#[tokio::test]
async fn one_providers_nonce_never_spends_under_another() {
    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let entropy = Entropy::new();
    let fresh = nonce::mint(&entropy).expect("the host has entropy");
    nonce::remember(
        &database,
        Provider::Slack,
        &fresh,
        afd_connector::Timing::default().state_ttl,
    )
    .await
    .expect("the nonce is remembered");

    let crossed = nonce::consume(&database, Provider::Linear, &fresh)
        .await
        .expect("the store answered");

    assert!(
        !crossed,
        "a Linear callback cannot spend a Slack connect's nonce"
    );
    assert!(
        nonce::consume(&database, Provider::Slack, &fresh)
            .await
            .expect("the store answered"),
        "the right provider still spends it"
    );
}

#[tokio::test]
async fn expired_nonce_is_refused() {
    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let entropy = Entropy::new();
    let stale = nonce::mint(&entropy).expect("the host has entropy");
    // The table refuses UPDATE, so the expired row is written expired.
    let mut connection = database.acquire().await.expect("a connection");
    sqlx::query(
        "INSERT INTO connector.oauth_nonces (provider, nonce_digest, created_at, expires_at) \
         VALUES ($1, sha256(convert_to($2, 'UTF8')), now(), clock_timestamp() - interval '1 second')",
    )
    .bind(Provider::Zoho.id())
    .bind(&stale)
    .execute(&mut *connection)
    .await
    .expect("the expired row is written");
    drop(connection);
    let spent = nonce::consume(&database, Provider::Zoho, &stale)
        .await
        .expect("the store answered");

    assert!(!spent, "an expired nonce answers nobody");
    assert!(
        !exists(&database, Provider::Zoho, &stale).await,
        "presenting an expired nonce removes it; nothing could spend it"
    );
}

/// Whether the nonce row for `(provider, nonce)` is still stored.
async fn exists(database: &afd_db::Db, provider: Provider, nonce: &str) -> bool {
    let mut connection = database.acquire().await.expect("a connection");
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM connector.oauth_nonces \
          WHERE provider = $1 AND nonce_digest = sha256(convert_to($2, 'UTF8')))",
    )
    .bind(provider.id())
    .bind(nonce)
    .fetch_one(&mut *connection)
    .await
    .expect("the existence check reads")
}
