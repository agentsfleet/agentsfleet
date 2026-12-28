//! A workspace's live set is read fresh: a fleet created or deleted shows in
//! the very next read, since a wall reads it on the notice that change
//! publishes, and an outage answers as an outage. It needs the lane's Postgres,
//! so `make test-integration` runs it.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::collections::{BTreeMap, BTreeSet};

use af_core::error_code;
use afd_api_wire::tail::FleetCounters;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{Window, counted_database};
use afd_db::test_util::{FleetSeed, TenantSeed, WorkspaceSeed, mint_id};
use afd_fleet_lifecycle::Fleets;

use crate::support::Lane;

#[tokio::test]
async fn each_read_sees_the_fleets_committed_before_it() {
    let lane = Lane::create().await;
    let first = lane.fleet().await;
    let set = |fleets: &[&af_core::id::Uuid7]| -> BTreeSet<String> {
        fleets.iter().map(ToString::to_string).collect()
    };
    let read = lane.fleets.live_set(&lane.workspace).await;
    assert_eq!(read.expect("readable"), set(&[&first]));

    let second = lane.fleet().await;
    let read = lane.fleets.live_set(&lane.workspace).await;
    assert_eq!(
        read.expect("readable"),
        set(&[&first, &second]),
        "a fleet created a moment ago is in the next read"
    );

    lane.delete(&lane.workspace, &first)
        .await
        .expect("the fleet deletes");
    let read = lane.fleets.live_set(&lane.workspace).await;
    assert_eq!(
        read.expect("readable"),
        set(&[&second]),
        "a deleted fleet is gone from the next read"
    );
    lane.cleanup().await;
}

#[tokio::test]
async fn a_read_on_a_dead_database_is_an_outage() {
    let fleets = Lane::with_dead_database();
    let workspace = crate::support::mint();
    let error = fleets
        .live_set(&workspace)
        .await
        .expect_err("nobody answers on the dead database");
    assert_eq!(error.code(), error_code::INTERNAL_DB_UNAVAILABLE);
    assert!(
        error.is_datastore_unavailable(),
        "an outage stays an outage"
    );

    let folded_error = fleets
        .live_set_with_counters(&workspace)
        .await
        .expect_err("live_set_with_counters also reports outage");
    assert_eq!(folded_error.code(), error_code::INTERNAL_DB_UNAVAILABLE);
}

#[tokio::test]
async fn live_set_with_counters_reads_all_fleets_and_counters_in_one_query() {
    let (lane, owner) = counted_database().await;
    let pool = lane.open(DbRole::Api, &[]).await;
    let fleets = Fleets::new(pool.clone());
    let (tenant, workspace, active_fleet, idle_fleet) =
        (mint_id(), mint_id(), mint_id(), mint_id());

    let mut conn = pool.acquire().await.expect("api conn");
    TenantSeed::new(&tenant)
        .name("live-set-counters")
        .insert(&mut *conn)
        .await
        .expect("tenant");
    WorkspaceSeed::new(&workspace, &tenant)
        .insert(&mut *conn)
        .await
        .expect("workspace");
    drop(conn);

    // Empty workspace returns an empty map in 1 query and 1 acquire.
    let acq_before = pool.acquires();
    let window = Window::open(&owner).await;
    let empty = fleets
        .live_set_with_counters(&workspace)
        .await
        .expect("empty workspace reads");
    let ran = window.close().await;
    assert!(empty.is_empty());
    assert_eq!(pool.acquires() - acq_before, 1);
    assert_eq!(ran.total(), 1);

    let mut conn = pool.acquire().await.expect("api conn");
    for (fleet, name) in [(&active_fleet, "active-one"), (&idle_fleet, "idle-one")] {
        FleetSeed::new(
            fleet,
            &workspace,
            &tenant,
            afd_state::sql::FLEET_STATUS_ACTIVE,
        )
        .name(name)
        .insert(&mut *conn)
        .await
        .expect("fleet");
    }
    drop(conn);

    let mut owner_conn = owner.acquire().await.expect("owner conn");
    sqlx::query(
        "INSERT INTO fleet.activity_counters \
           (fleet_id, event_count, budget_used_nanos, created_at, updated_at) \
         VALUES ($1, 7, 42000, now(), now())",
    )
    .bind(&active_fleet)
    .execute(&mut *owner_conn)
    .await
    .expect("seed counters");
    drop(owner_conn);

    let acq_before = pool.acquires();
    let window = Window::open(&owner).await;
    let combined = fleets
        .live_set_with_counters(&workspace)
        .await
        .expect("combined read");
    let ran = window.close().await;

    assert_eq!(pool.acquires() - acq_before, 1);
    assert_eq!(ran.total(), 1);
    assert_eq!(
        combined,
        BTreeMap::from([
            (
                active_fleet.to_string(),
                FleetCounters {
                    events_processed: 7,
                    budget_used_nanos: 42_000,
                },
            ),
            (
                idle_fleet.to_string(),
                FleetCounters {
                    events_processed: 0,
                    budget_used_nanos: 0,
                },
            ),
        ])
    );

    owner.close().await;
    pool.close().await;
    lane.cleanup().await;
}
