//! Integration coverage for `afd_http::services::schedule::SchedulePlane`
//! `change` delegation and `once`-schedule retirement on `fire`.
#![expect(
    clippy::expect_used,
    reason = "integration test fails loudly on unmet setup preconditions"
)]

use af_core::{clock, test_util::trace::Capture};
use af_crypto::entropy::Entropy;
use afd_cron::{Change, Fire, NewSchedule, Schedules, Source};
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, OwnedRows, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_http::services::{FleetSchedules as _, SchedulePlane};
use afd_turns::Turns;

#[tokio::test]
async fn test_integration_schedule_plane_change_and_once_fire_retirement() {
    let _capture = Capture::install();
    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let (bus, _server) = afd_bus::test_util::detached().expect("in-process bus");
    let mut cleanup = OwnedRows::new(&lane);

    let now = clock::now();
    let (tenant, workspace, fleet) = (mint_id(), mint_id(), mint_id());
    cleanup.record("DELETE FROM identity.tenants WHERE id = $1", &tenant);
    let mut conn = database.acquire().await.expect("conn");
    TenantSeed::new(&tenant)
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("tenant");
    WorkspaceSeed::new(&workspace, &tenant)
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("workspace");
    FleetSeed::new(&fleet, &workspace, &tenant, "active")
        .name("plane-sched-fleet")
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("fleet");
    drop(conn);

    let store = Schedules::new(database.clone(), Entropy::new()).with_bus(bus.clone());
    let turns = Turns::new(database.clone(), bus.clone(), Entropy::new());
    let plane = SchedulePlane::new(store, Fire::new(turns), Entropy::new());

    let created = plane
        .create(
            &workspace,
            NewSchedule {
                fleet: &fleet,
                cron: "*/5 * * * *",
                timezone: "UTC",
                message: "initial",
                source: Source::Api,
                once: true,
                exact_timing: true,
                max_iterations: None,
                daemon: false,
            },
            now,
        )
        .await
        .expect("create")
        .expect("admitted");

    // Covers `SchedulePlane::change` (`afd_http/src/services/schedule/plane.rs:52-56`).
    let updated = plane
        .change(
            &workspace,
            &fleet,
            &created.schedule_id,
            Change {
                cron: None,
                timezone: None,
                message: Some("updated once"),
                desired_status: None,
                exact_timing: None,
                max_iterations: None,
                daemon: None,
            },
            now,
        )
        .await
        .expect("change")
        .expect("updated schedule");
    assert_eq!(updated.message, "updated once");

    // Covers `SchedulePlane::fire` once-schedule retirement (`plane.rs:110-120`).
    let target = plane
        .fire_target(&created.schedule_id)
        .await
        .expect("fire_target")
        .expect("target exists");
    let _fired = plane
        .fire(&created.schedule_id, &target, "once-fire-msg-1", now)
        .await
        .expect("fire once schedule");
    assert!(
        plane
            .one(&workspace, &fleet, &created.schedule_id)
            .await
            .expect("one after retire")
            .is_none()
    );

    cleanup.finish().await.expect("cleanup");
    database.close().await;
    lane.cleanup().await;
}
