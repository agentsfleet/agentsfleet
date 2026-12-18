//! Proves `loops.runs` issuance, reassignment, metering, stale fences, and upload scoping.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use crate::rows::{LAPSE, Row};
use crate::seed::{self, MODEL, POSTURE, PROVIDER, Seeded, seeded};
use crate::support::Fixtures;
use afd_fleet::run::{Billed, Delivery, Kind, Refused};

fn billed(tenant_id: &af_core::id::Uuid7) -> Billed<'_> {
    Billed {
        tenant_id,
        posture: POSTURE,
        provider: PROVIDER,
        model: MODEL,
    }
}

#[tokio::test]
async fn test_a_lapsed_run_is_reassigned_not_re_pulled() {
    let fixtures = Fixtures::create().await;
    let Seeded {
        runners: [first, second],
        fleet,
        tenant,
        ..
    } = seeded::<2>(&fixtures).await;
    let (runs, now) = (fixtures.runs(), fixtures.enrolled_at());

    let held = seed::select_fleet(&runs, &first, &fleet)
        .await
        .expect("the fleet is leasable");
    assert_eq!(held.opened.received.delivery, Delivery::First);

    let issued = runs
        .issue(&first, &held, billed(&tenant), now)
        .await
        .expect("the run row must be written")
        .expect("the assignment is still held");
    assert_eq!(
        fixtures.text(Row::Run(&issued.run_id), "status").await,
        Some("active".to_owned()),
    );

    fixtures
        .age(Row::Thread(&fleet), "run_expires_at", LAPSE)
        .await;
    let reassigned = seed::select_fleet(&runs, &second, &fleet)
        .await
        .expect("a lapsed assignment is winnable");
    assert_eq!(reassigned.kind, Kind::Reassigned);
    assert_eq!(reassigned.turn_id, held.turn_id);
    assert!(reassigned.fence > held.fence);
    assert_eq!(
        fixtures.text(Row::Run(&issued.run_id), "status").await,
        Some("expired".to_owned()),
    );
    fixtures.cleanup().await;
}

#[tokio::test]
async fn test_every_run_meters_from_its_own_issue() {
    let fixtures = Fixtures::create().await;
    let Seeded {
        runners: [first, second],
        fleet,
        tenant,
        ..
    } = seeded::<2>(&fixtures).await;
    let runs = fixtures.runs();

    let held = seed::select_fleet(&runs, &first, &fleet)
        .await
        .expect("the fleet is leasable");
    runs.issue(&first, &held, billed(&tenant), fixtures.enrolled_at())
        .await
        .expect("fresh run")
        .expect("still held");
    let dead_holders_cursor = fixtures.metered_since(&fleet).await;

    fixtures
        .age(Row::Thread(&fleet), "run_expires_at", LAPSE)
        .await;
    let reassigned = seed::select_fleet(&runs, &second, &fleet)
        .await
        .expect("lapsed assignment");
    assert_eq!(reassigned.kind, Kind::Reassigned);
    runs.issue(
        &second,
        &reassigned,
        billed(&tenant),
        fixtures.enrolled_at(),
    )
    .await
    .expect("reassigned run")
    .expect("still held");
    assert!(fixtures.metered_since(&fleet).await > dead_holders_cursor);
    fixtures.cleanup().await;
}

#[tokio::test]
async fn test_a_stale_assignment_writes_no_run() {
    let fixtures = Fixtures::create().await;
    let Seeded {
        runners: [first, second],
        fleet,
        tenant,
        ..
    } = seeded::<2>(&fixtures).await;
    let (runs, now) = (fixtures.runs(), fixtures.enrolled_at());
    let held = seed::select_fleet(&runs, &first, &fleet)
        .await
        .expect("leasable");
    fixtures
        .age(Row::Thread(&fleet), "run_expires_at", LAPSE)
        .await;

    let expired = runs
        .issue(&first, &held, billed(&tenant), fixtures.enrolled_at())
        .await
        .expect("fenced insert");
    assert!(matches!(expired, Err(Refused::Fenced(_))));

    assert!(
        runs.assign(&held.fleet_id, &second, afd_runner::timing::RUN_TTL)
            .await
            .expect("assign")
            .is_some()
    );
    let superseded = runs
        .issue(&first, &held, billed(&tenant), now)
        .await
        .expect("fenced insert");
    assert!(matches!(superseded, Err(Refused::Fenced(_))));
    let mut conn = fixtures.database.acquire().await.expect("database");
    let active: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM loops.runs WHERE fleet_id = $1 AND status = 'active'",
    )
    .bind(&fleet)
    .fetch_one(&mut *conn)
    .await
    .expect("active runs");
    assert_eq!(active, 0);
    drop(conn);
    fixtures.cleanup().await;
}
