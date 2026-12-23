//! Live Postgres tests for `fleet.access_restrictions` and `fleet.repositories`
//! policy readers (`afd_fleet::policy::access`).
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;
use af_fleet_runtime::config::Access;
use afd_api_wire::access::namespace;
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{
    AccessRestrictionSeed, FleetRepositorySeed, FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed,
    mint_id,
};
use afd_fleet::policy::access::{CheckoutRepositories, Restrictions, is_restricted_on};
use afd_state::FleetStatus;

struct Lane {
    database: Db,
    fleet: Uuid7,
    other: Uuid7,
}

impl Lane {
    async fn seed() -> Self {
        let database = TestDatabase::shared().open(DbRole::Api, &[]).await;
        let (tenant, workspace) = (mint_id(), mint_id());
        let lane = Self {
            database,
            fleet: mint_id(),
            other: mint_id(),
        };
        let mut connection = lane.database.acquire().await.expect("a connection");
        TenantSeed::new(&tenant)
            .insert(&mut *connection)
            .await
            .expect("the tenant seeds");
        WorkspaceSeed::new(&workspace, &tenant)
            .insert(&mut *connection)
            .await
            .expect("the workspace seeds");
        for fleet in [&lane.fleet, &lane.other] {
            FleetSeed::new(fleet, &workspace, &tenant, FleetStatus::Active.as_str())
                .insert(&mut *connection)
                .await
                .expect("the fleet seeds");
        }
        lane
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn restrictions_are_scoped_per_fleet_and_namespace() {
    let lane = Lane::seed().await;
    let mut connection = lane.database.acquire().await.expect("a connection");
    AccessRestrictionSeed::new(&lane.fleet, namespace::VAULT, "github")
        .insert(&mut *connection)
        .await
        .expect("vault restriction");
    AccessRestrictionSeed::new(&lane.fleet, namespace::MCP, "notion")
        .insert(&mut *connection)
        .await
        .expect("mcp restriction");
    AccessRestrictionSeed::new(&lane.other, namespace::VAULT, "sentry")
        .insert(&mut *connection)
        .await
        .expect("other fleet restriction");

    let restrictions = Restrictions::read_on(&mut connection, &lane.fleet)
        .await
        .expect("restrictions read");
    assert!(restrictions.is_vault_restricted("github"));
    assert!(!restrictions.is_vault_restricted("sentry"));
    assert!(!restrictions.is_vault_restricted("notion"));
    assert!(restrictions.is_mcp_restricted("notion"));
    assert!(!restrictions.is_mcp_restricted("github"));

    assert!(
        is_restricted_on(&mut connection, &lane.fleet, namespace::VAULT, "github")
            .await
            .expect("check github")
    );
    assert!(
        !is_restricted_on(&mut connection, &lane.fleet, namespace::VAULT, "sentry")
            .await
            .expect("check sentry")
    );
    assert!(
        is_restricted_on(&mut connection, &lane.other, namespace::VAULT, "sentry")
            .await
            .expect("check other sentry")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn checkout_repositories_build_provider_scoped_binding() {
    let lane = Lane::seed().await;
    let mut connection = lane.database.acquire().await.expect("a connection");
    FleetRepositorySeed::new(&lane.fleet, "github", "acme/widgets")
        .base_branch("main")
        .insert(&mut *connection)
        .await
        .expect("github repo");
    FleetRepositorySeed::new(&lane.fleet, "gitlab", "group/service")
        .insert(&mut *connection)
        .await
        .expect("gitlab repo");
    FleetRepositorySeed::new(&lane.other, "github", "other/repo")
        .insert(&mut *connection)
        .await
        .expect("other fleet repo");

    let repos = CheckoutRepositories::read_on(&mut connection, &lane.fleet)
        .await
        .expect("checkout repos read");
    let available = std::collections::BTreeMap::from([("github", None)]);
    let binding = repos
        .binding(&available, Access::Write)
        .expect("binding present");
    assert_eq!(binding.access(), Access::Write);
    let listed: Vec<&str> = binding.repositories().iter().map(Box::as_ref).collect();
    assert_eq!(listed, vec!["acme/widgets"]);
    assert_eq!(binding.base_for("acme/widgets"), Some("main"));
    assert_eq!(binding.provider_for("acme/widgets"), "github");

    let both = std::collections::BTreeMap::from([
        ("github", None),
        ("gitlab", Some("https://git.acme.internal/")),
    ]);
    let both_binding = repos
        .binding(&both, Access::Write)
        .expect("both providers bind");
    let both_listed: Vec<&str> = both_binding
        .repositories()
        .iter()
        .map(Box::as_ref)
        .collect();
    assert_eq!(both_listed, vec!["acme/widgets", "group/service"]);
    assert_eq!(both_binding.provider_for("group/service"), "gitlab");
    assert_eq!(
        both_binding.origin_for("group/service"),
        Some("https://git.acme.internal/")
    );
}
