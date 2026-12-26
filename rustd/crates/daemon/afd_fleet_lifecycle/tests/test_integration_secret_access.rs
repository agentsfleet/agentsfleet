//! Active fleets that explicitly restricted a workspace secret or app are
//! reported by `Fleets::secret_restrictions`, excluding archived fleets and
//! MCP-namespace restrictions.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use afd_api_wire::access::namespace;
use afd_db::test_util::AccessRestrictionSeed;

use crate::support::Lane;

const SECRET: &str = "sentry";

#[tokio::test(flavor = "multi_thread")]
async fn only_active_fleets_with_vault_restrictions_are_listed() {
    let lane = Lane::create().await;
    let restricted = lane.fleet().await;
    let mcp_only = lane.fleet().await;
    let archived = lane.fleet().await;

    AccessRestrictionSeed::new(&restricted, namespace::VAULT, SECRET)
        .insert(&mut *lane.connection().await)
        .await
        .expect("seeding vault restriction");
    AccessRestrictionSeed::new(&mcp_only, namespace::MCP, SECRET)
        .insert(&mut *lane.connection().await)
        .await
        .expect("seeding mcp restriction");
    AccessRestrictionSeed::new(&archived, namespace::VAULT, SECRET)
        .insert(&mut *lane.connection().await)
        .await
        .expect("seeding archived restriction");
    lane.archive(&archived).await;

    let restrictions = lane
        .fleets
        .secret_restrictions(&lane.workspace)
        .await
        .expect("secret restrictions read");

    let fleets: Vec<_> = restrictions
        .get(SECRET)
        .expect("restricted fleet is listed")
        .iter()
        .map(|fleet| fleet.id.clone())
        .collect();
    assert_eq!(fleets, [restricted]);
    assert_eq!(restrictions.len(), 1);

    lane.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn another_workspaces_restriction_leaks_nothing() {
    let lane = Lane::create().await;
    let elsewhere = lane.another_workspace().await;
    let foreign = lane.fleet_at(&elsewhere, crate::support::NOW).await;
    AccessRestrictionSeed::new(&foreign, namespace::VAULT, SECRET)
        .insert(&mut *lane.connection().await)
        .await
        .expect("seeding foreign restriction");

    let restrictions = lane
        .fleets
        .secret_restrictions(&lane.workspace)
        .await
        .expect("secret restrictions read");

    assert!(restrictions.is_empty());
    lane.cleanup().await;
}
