//! The schedules plane's run-guarded change and delete over live Postgres.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::pin::Pin;

use af_crypto::entropy::Entropy;
use afd_cron::{Change, DesiredStatus, Fire, Refused, Schedules};
use afd_db::Precondition;
use afd_db::config::DbRole;
use afd_db::test_util::{TestDatabase, mint_id};
use afd_http::services::FleetSchedules as _;
use afd_http::services::SchedulePlane;
use sqlx::PgConnection;

use crate::harness;

/// A guard that answers its verdict every time it is asked.
struct Verdict(bool);

impl Precondition for Verdict {
    fn holds<'c>(
        &'c self,
        _connection: &'c mut PgConnection,
    ) -> Pin<Box<dyn Future<Output = sqlx::Result<bool>> + Send + 'c>> {
        Box::pin(std::future::ready(Ok(self.0)))
    }
}

/// A pause, the smallest change a runner may ask for.
fn pause() -> Change<'static> {
    Change {
        desired_status: Some(DesiredStatus::Paused),
        ..Change::default()
    }
}

#[tokio::test]
async fn a_guarded_change_refuses_an_unheld_run_and_finds_no_unknown_schedule() {
    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let plane = SchedulePlane::new(
        Schedules::new(database.clone(), Entropy::new()),
        Fire::new(afd_turns::Turns::for_tests(
            database.clone(),
            harness::bus().await,
        )),
        Entropy::new(),
    );
    let (fleet, schedule) = (mint_id(), mint_id());

    let refused = plane
        .change_guarded(
            &fleet,
            &schedule,
            pause(),
            jiff::Timestamp::now(),
            &Verdict(false),
        )
        .await
        .expect("the lane's Postgres answers");
    assert_eq!(refused.err(), Some(Refused::Unheld));

    let absent = plane
        .change_guarded(
            &fleet,
            &schedule,
            pause(),
            jiff::Timestamp::now(),
            &Verdict(true),
        )
        .await
        .expect("the lane's Postgres answers");
    assert!(
        matches!(absent, Ok(None)),
        "no row carries the schedule: {absent:?}"
    );

    let del_refused = plane
        .delete_guarded(&fleet, &schedule, &Verdict(false))
        .await
        .expect("the lane's Postgres answers");
    assert_eq!(del_refused.err(), Some(Refused::Unheld));

    let del_absent = plane
        .delete_guarded(&fleet, &schedule, &Verdict(true))
        .await
        .expect("the lane's Postgres answers");
    assert_eq!(del_absent, Ok(false));

    database.close().await;
    lane.cleanup().await;
}
