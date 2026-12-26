//! Where an account's inbound events route after a reinstall or a Disconnect.
//!
//! A routing row is keyed by provider and account across every organization, so
//! the two verbs that write it have to answer for rows other organizations hold:
//! a Slack reinstall moves the account's one row to the organization that
//! reinstalled it, and a Disconnect removes only the disconnecting
//! organization's rows.

use super::disconnect::{ACCOUNT_A, ACCOUNT_B, PROVIDER, account, grant};
use super::*;

#[tokio::test]
async fn a_slack_reinstall_into_another_organization_moves_the_accounts_route() {
    let vendor = FakeAtlassian::serving().await;
    let round = Round::create(&vendor).await;
    let other_tenant = mint_id();
    let mut conn = round.database.acquire().await.expect("a pooled connection");
    TenantSeed::new(&other_tenant)
        .name("other connect fixture")
        .insert(&mut *conn)
        .await
        .expect("second tenant inserts");
    drop(conn);
    let now = NOW;
    let moving = account(&round, ACCOUNT_A);
    for tenant in [&round.tenant, &other_tenant] {
        round
            .grants()
            .land(tenant, PROVIDER, &grant(&moving), now)
            .await
            .expect("each install lands");
    }

    assert_eq!(
        routes_of(&round, &moving).await,
        std::slice::from_ref(&other_tenant),
        "one row, re-pointed at the organization that installed last"
    );

    sqlx::query("DELETE FROM identity.tenants WHERE id = $1")
        .bind(&other_tenant)
        .execute(&mut *round.database.acquire().await.expect("connection"))
        .await
        .expect("cleanup second tenant");
    round.cleanup().await;
}

#[tokio::test]
async fn a_disconnect_removes_only_its_own_organizations_routes() {
    let vendor = FakeAtlassian::serving().await;
    let round = Round::create(&vendor).await;
    let other_tenant = mint_id();
    let mut conn = round.database.acquire().await.expect("a pooled connection");
    TenantSeed::new(&other_tenant)
        .name("other connect fixture")
        .insert(&mut *conn)
        .await
        .expect("second tenant inserts");
    drop(conn);
    let now = NOW;
    let leaving = account(&round, ACCOUNT_A);
    let staying = account(&round, ACCOUNT_B);
    round
        .grants()
        .land(&round.tenant, PROVIDER, &grant(&leaving), now)
        .await
        .expect("the leaving organization's install lands");
    round
        .grants()
        .land(&other_tenant, PROVIDER, &grant(&staying), now)
        .await
        .expect("the staying organization's install lands");

    round
        .grants()
        .forget(&round.tenant, PROVIDER)
        .await
        .expect("the disconnect commits");

    assert_eq!(routes_of(&round, &leaving).await, [] as [Uuid7; 0]);
    assert_eq!(
        routes_of(&round, &staying).await,
        std::slice::from_ref(&other_tenant),
        "another organization's route for the same provider survives the disconnect"
    );

    sqlx::query("DELETE FROM identity.tenants WHERE id = $1")
        .bind(&other_tenant)
        .execute(&mut *round.database.acquire().await.expect("connection"))
        .await
        .expect("cleanup second tenant");
    round.cleanup().await;
}

/// Every organization this provider routes `account` to.
async fn routes_of(round: &Round, account: &str) -> Vec<Uuid7> {
    let mut connection = round.database.acquire().await.expect("a pooled connection");
    sqlx::query_scalar(
        "SELECT tenant_id FROM connector.installs \
         WHERE provider = $1 AND external_account_id = $2",
    )
    .bind(PROVIDER.id())
    .bind(account)
    .fetch_all(&mut *connection)
    .await
    .expect("the routing read runs")
}
