//! What must hold after any ordering: one live holder, one full host.

use super::{
    expiry::snapshot,
    fixture::Running,
    replica::{Replica, original},
};
use af_core::{clock, id::Uuid7};
use jiff::Timestamp;
use sqlx::Connection as _;

const LIVE_HOLDERS: &str = "\
SELECT id FROM loops.runs
WHERE fleet_id = $1 AND status = $2 AND run_expires_at > clock_timestamp()";
const EVENT_RUNS: &str = "\
SELECT count(*) FROM loops.runs l
JOIN (SELECT id FROM loops.active_turns UNION ALL SELECT id FROM loops.done_turns) e ON e.id = l.turn_id
WHERE l.fleet_id = $1 AND e.id = $2";
const HOST_OCCUPANCY: &str = "\
SELECT r.worker_count::bigint,
  (SELECT count(*) FROM loops.runs l WHERE l.runner_id = r.id AND l.status = $2
     AND l.run_expires_at > clock_timestamp())
FROM runner.runners r WHERE r.id = $1";

pub(super) struct Outcome<'a> {
    pub(super) order: &'a str,
    pub(super) original_event: &'a Uuid7,
    pub(super) readmitted: &'a Uuid7,
    pub(super) expired: (Timestamp, Timestamp, Timestamp),
}

pub(super) async fn assert_one_holder(
    running: &Running,
    _replica: &Replica,
    outcome: &Outcome<'_>,
) {
    let order = outcome.order;
    let after = snapshot(running).await;
    assert_eq!(
        (after.0, after.1),
        (outcome.expired.0, outcome.expired.1),
        "{order}: the refused usage report moved neither the old deadline nor its meter"
    );
    assert_eq!(
        original(running).await,
        (
            outcome.original_event.clone(),
            afd_state::sql::RUN_STATUS_EXPIRED.to_owned()
        ),
        "{order}: reassignment retires the original holder's row"
    );
    assert_eq!(
        live_holders(running).await,
        vec![outcome.readmitted.clone()],
        "{order}: exactly one live holder, and it is the re-admitting replica"
    );
    assert_eq!(
        event_runs(running, outcome.original_event).await,
        2,
        "{order}: one expired and one reassigned run; no third assignment"
    );
    assert_host_full(running, order).await;
    let loaded = running
        .fixtures
        .plane()
        .runs
        .load_for_renew(outcome.readmitted, &running.runner)
        .await
        .expect("load_for_renew reads live winner");
    assert!(loaded.is_some());
    let winner_fence: i64 =
        sqlx::query_scalar("SELECT fencing_token FROM loops.runs WHERE id = $1")
            .bind(outcome.readmitted)
            .fetch_one(&mut *running.fixtures.database.acquire().await.expect("read"))
            .await
            .expect("winner fence");
    let accepted = running
        .fixtures
        .plane()
        .record_usage_report(
            &running.runner,
            outcome.readmitted,
            u64::try_from(winner_fence).expect("positive fence"),
            &[],
            clock::now(),
        )
        .await;
    assert!(
        accepted.is_ok(),
        "{order}: the winning holder keeps reporting usage, got {accepted:?}"
    );
    sqlx::query("UPDATE loops.runs SET model = 'unpriced-fixture-model' WHERE id = $1")
        .bind(outcome.readmitted)
        .execute(&mut *running.fixtures.database.acquire().await.expect("update"))
        .await
        .expect("set unpriced model");
    let unpriced = running
        .fixtures
        .plane()
        .record_usage_report(
            &running.runner,
            outcome.readmitted,
            u64::try_from(winner_fence).expect("positive fence"),
            &[],
            clock::now(),
        )
        .await;
    assert!(
        unpriced.is_ok(),
        "{order}: unpriced model fails open on renewal coverage, got {unpriced:?}"
    );
}

async fn live_holders(running: &Running) -> Vec<Uuid7> {
    sqlx::query_scalar(LIVE_HOLDERS)
        .bind(&running.fleet)
        .bind(afd_state::sql::RUN_STATUS_ACTIVE)
        .fetch_all(&mut *running.fixtures.database.acquire().await.expect("read"))
        .await
        .expect("live holders")
}

async fn event_runs(running: &Running, event: &Uuid7) -> i64 {
    sqlx::query_scalar(EVENT_RUNS)
        .bind(&running.fleet)
        .bind(event)
        .fetch_one(&mut *running.fixtures.database.acquire().await.expect("read"))
        .await
        .expect("runs for the event")
}

pub(super) async fn assert_host_full(running: &Running, order: &str) {
    let mut connection = running.fixtures.database.acquire().await.expect("census");
    let (workers, occupied): (i64, i64) = sqlx::query_as(HOST_OCCUPANCY)
        .bind(&running.runner)
        .bind(afd_state::sql::RUN_STATUS_ACTIVE)
        .fetch_one(&mut *connection)
        .await
        .expect("host occupancy");
    assert_eq!(
        (workers, occupied),
        (1, 1),
        "{order}: one worker, one live run"
    );
    let mut tx = connection.begin().await.expect("census transaction");
    let capacity = afd_runner::capacity::lock(
        &mut tx,
        &running.runner,
        afd_runner::capacity::Work::Existing,
        None,
    )
    .await
    .expect("lock host")
    .expect("host exists");
    assert!(
        !capacity.can_assign(),
        "{order}: no further assignment fits"
    );
    tx.rollback().await.expect("release census");
}
