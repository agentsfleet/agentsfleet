//! The assignment opens the delivery: one statement assigns the thread,
//! reads the fleet, stamps the turn's fence and opens its event, and
//! answers the fleet's counters, so the assignment path costs the scan and the
//! assignment, and nothing after it reads the delivery again.
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use af_core::id::Uuid7;
use af_core::turn::status;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{self, Ran, Window};
use afd_fleet::run::{Acquired, Delivery, Runs};

use crate::rows::{LAPSE, Row};
use crate::seed::{Seeded, seeded, select_fleet};
use crate::support::Fixtures;

/// The turn's stamped fence and whether an assignment delivered it, its thread's
/// token, and whether its event is open.
const DELIVERY: &str = "SELECT a.run_fence, a.run_fence IS NOT NULL, s.fencing_token, \
    (SELECT count(*) FROM loops.active_turns e WHERE e.id = a.id AND e.opened_at IS NOT NULL) \
    FROM loops.active_turns a LEFT JOIN loops.threads s ON s.id = a.thread_id \
    WHERE a.id = $1";

/// What [`DELIVERY`] answers.
type DeliveryState = (Option<i64>, bool, Option<i64>, i64);

/// A private database with the statement counter installed, and its owner.
async fn counted() -> (Fixtures, afd_db::Db) {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    (fixtures, owner)
}

/// The runner's assignment on `fleet`, and every statement it sent.
async fn assignment_counted(
    owner: &afd_db::Db,
    runs: &Runs,
    runner: &Uuid7,
    fleet: &Uuid7,
) -> (Option<Acquired>, Ran) {
    let window = Window::open(owner).await;
    let acquired = select_fleet(runs, runner, fleet).await;
    (acquired, window.close().await)
}

async fn delivery(fixtures: &Fixtures, event: &Uuid7) -> DeliveryState {
    sqlx::query_as(DELIVERY)
        .bind(event)
        .fetch_one(&mut *fixtures.database.acquire().await.expect("observer"))
        .await
        .expect("delivery state")
}

// Value: protects=the assignment path's statement count; fails_when=a delivery
// write or setup read leaves the assignment statement; why_new=no test counted the
// assignment path; seam=none; no_claim=the scan's own plan.
#[tokio::test]
async fn assignment_opens_event_and_stamps_delivery() {
    let (fixtures, owner) = counted().await;
    let Seeded {
        runners: [runner],
        fleet,
        turn_id,
        tenant,
    } = seeded::<1>(&fixtures).await;
    let runs = fixtures.runs_with_dead_bus();

    let (acquired, ran) = assignment_counted(&owner, &runs, &runner, &fleet).await;
    let acquired = acquired.expect("the seeded fleet is assigned");

    assert_eq!(acquired.turn_id, turn_id);
    assert_eq!(acquired.opened.received.delivery, Delivery::First);
    assert_eq!(
        acquired.opened.tenant_id, tenant,
        "the payer rides the assignment"
    );
    let (fence, delivered, token, rows) = delivery(&fixtures, &turn_id).await;
    assert!(delivered, "the assignment stamped the fence");
    assert_eq!(rows, 1, "the event is open");
    assert_eq!(fence, token, "the turn carries the thread's fence");
    let status: String = sqlx::query_scalar("SELECT status FROM loops.active_turns WHERE id = $1")
        .bind(&turn_id)
        .fetch_one(&mut *fixtures.database.acquire().await.expect("observer"))
        .await
        .expect("event status");
    assert_eq!(status, status::RECEIVED);
    assert_eq!(
        ran.total(),
        1,
        "single-statement SKIP LOCKED lane claim: {:?}",
        ran.statements()
    );
    drop(runs);
    owner.close().await;
    fixtures.cleanup().await;
}

// Value: protects=an archived fleet runs nothing; fails_when=the assignment moves a
// fence or opens a row for a fleet archived after the scan; why_new=the assignment
// now reads the fleet itself; seam=none; no_claim=an archive mid-run.
#[tokio::test]
async fn assignment_on_archived_fleet_takes_nothing() {
    let fixtures = Fixtures::create().await;
    let Seeded {
        runners: [runner],
        fleet,
        turn_id,
        ..
    } = seeded::<1>(&fixtures).await;
    let before = delivery(&fixtures, &turn_id).await;
    // The archive lands after a scan found the fleet: the assignment statement is
    // run alone, with the binds the assignment path sends.
    sqlx::query("UPDATE fleet.fleets SET status = 'archived' WHERE id = $1")
        .bind(&fleet)
        .execute(&mut *fixtures.database.acquire().await.expect("operator"))
        .await
        .expect("the operator archives the fleet");
    let assigned = sqlx::query(afd_fleet::run::sql::queue::ASSIGN_HEAD)
        .bind(&fleet)
        .bind(&runner)
        .bind(afd_runner::timing::RUN_TTL)
        .bind(afd_runner::timing::RUNNER_OFFLINE_AFTER)
        .bind(afd_state::sql::RUNNER_STATUS_ACTIVE)
        .bind(afd_state::sql::RUN_STATUS_ACTIVE)
        .bind(afd_state::sql::RUN_STATUS_EXPIRED)
        .bind(af_wire::durable_task::CAPABILITY)
        .bind(af_wire::durable_task::DurableTaskState::Ready.as_str())
        .bind(af_wire::durable_task::DurableTaskState::Running.as_str())
        .bind(afd_state::sql::FLEET_STATUS_ACTIVE)
        .bind(status::RECEIVED)
        .bind(true)
        .bind(afd_turns::Producer::QuestionAnswer.as_str())
        .bind(None::<&Uuid7>)
        .bind(afd_billing::nanos::MS_PER_SEC)
        .bind(afd_billing::RUN_NANOS_PER_SEC)
        .bind(af_wire::usage::LineKind::Runtime.as_str())
        .bind(i64::from(u32::MAX))
        .bind(afd_db::test_util::mint_id())
        .bind(None::<&Uuid7>)
        .bind(af_core::lane::lane_type::CHAT)
        .bind(af_core::lane::lane_type::TASK)
        .bind(af_core::lane::status::RUNNING)
        .bind(afd_turns::Producer::SlackMention.as_str())
        .bind(afd_app::Provider::Slack.id())
        .bind(afd_app::slack::PERSON_ACTOR_PATTERN)
        .bind(afd_app::slack::PERSON_ACTOR_SEPARATOR)
        .bind(None::<i64>)
        .bind(af_core::lane::status::ASSIGNING)
        .fetch_optional(&mut *fixtures.database.acquire().await.expect("contender"))
        .await
        .expect("the assignment statement runs");

    assert!(assigned.is_none(), "an archived fleet is assigned nothing");
    assert_eq!(
        delivery(&fixtures, &turn_id).await,
        before,
        "no fence moved, nothing was stamped and no row opened"
    );
    fixtures.cleanup().await;
}

// Value: protects=redelivery classified in the assignment; fails_when=a repeat or a
// finished event needs a status read after the assignment; why_new=the classification
// moved into the insert's conflict arm; seam=none; no_claim=a reassignment's billing.
#[tokio::test]
async fn assignment_redelivery_reports_repeat_in_one_statement() {
    let (fixtures, owner) = counted().await;
    let Seeded {
        runners: [runner],
        fleet,
        turn_id,
        ..
    } = seeded::<1>(&fixtures).await;
    let runs = fixtures.runs_with_dead_bus();
    let first = select_fleet(&runs, &runner, &fleet)
        .await
        .expect("the first assignment");
    assert_eq!(first.opened.received.delivery, Delivery::First);

    // The holder stops renewing: a lapsed run's turn is assigned again.
    fixtures
        .age(Row::Thread(&fleet), "run_expires_at", LAPSE)
        .await;
    let (repeat, ran) = assignment_counted(&owner, &runs, &runner, &fleet).await;
    let repeat = repeat.expect("the lapsed turn is assigned again");
    assert_eq!(repeat.turn_id, turn_id);
    assert_eq!(repeat.opened.received.delivery, Delivery::Repeat);
    assert_eq!(
        repeat.opened.received.counters, None,
        "a repeat carries no counters"
    );
    assert!(repeat.redelivered);
    assert_eq!(
        ran.total(),
        3,
        "claim miss, fallback scan, and assignment with no status read after: {:?}",
        ran.statements()
    );

    // The event finished while its turn was still unsettled.
    sqlx::query("UPDATE loops.active_turns SET status = $2 WHERE id = $1")
        .bind(&turn_id)
        .bind(status::PROCESSED)
        .execute(&mut *fixtures.database.acquire().await.expect("observer"))
        .await
        .expect("the event row finishes");
    fixtures
        .age(Row::Thread(&fleet), "run_expires_at", LAPSE)
        .await;
    let (terminal, ran) = assignment_counted(&owner, &runs, &runner, &fleet).await;
    let terminal = terminal.expect("the finished turn is assigned again");
    assert_eq!(terminal.opened.received.delivery, Delivery::Terminal);
    assert_eq!(
        ran.total(),
        3,
        "claim miss, fallback scan, and assignment with no status read after: {:?}",
        ran.statements()
    );
    drop(runs);
    owner.close().await;
    fixtures.cleanup().await;
}

// Value: protects=the opening frame's counters; fails_when=the assignment answers the
// counter row as its own statement saw it, missing its own insert;
// why_new=the counters moved into the statement that inserts; seam=none;
// no_claim=a concurrent insert, which the next frame repairs.
#[tokio::test]
async fn assignment_counters_include_its_own_event() {
    let fixtures = Fixtures::create().await;
    let Seeded {
        runners: [runner],
        fleet,
        ..
    } = seeded::<1>(&fixtures).await;
    // Three finished events; the counting trigger moves the counter to 3.
    sqlx::query(
        "INSERT INTO loops.done_turns (thread_id, fleet_id, workspace_id, id, actor, kind, status, \
         request_json, opened_at, settled_at, created_at) \
         SELECT f.id, f.id, f.workspace_id, uuidv7(), 'fixture:steer', 'chat', $2, '{}', now(), now(), \
         now() \
         FROM fleet.fleets f, generate_series(1, 3) WHERE f.id = $1",
    )
    .bind(&fleet)
    .bind(status::PROCESSED)
    .execute(&mut *fixtures.database.acquire().await.expect("observer"))
    .await
    .expect("three earlier events");
    let runs = fixtures.runs_with_dead_bus();

    let assigned = select_fleet(&runs, &runner, &fleet)
        .await
        .expect("the seeded fleet is assigned");
    let counters = assigned
        .opened
        .received
        .counters
        .expect("a first delivery carries counters");
    assert_eq!(
        counters.events_processed, 4,
        "the snapshot plus its own row"
    );
    assert_eq!(
        afd_turns::view::fleet_counters(&fixtures.database, &fleet)
            .await
            .expect("committed counters")
            .events_processed,
        4
    );
    fixtures.cleanup().await;
}
