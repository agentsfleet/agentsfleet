//! One issued, active run with a funded tenant behind it.
//!
//! Builds on `fleet_run_seed` through the assignment, narrative log and run row,
//! so report tests share the same funded starting state.
#![expect(
    clippy::expect_used,
    reason = "test support: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;
use afd_billing::RUN_NANOS_PER_SEC;
use afd_billing::nanos::MS_PER_SEC;
use afd_fleet::run::usage::Pricing;
use afd_fleet::run::{Billed, Delivery, Fence, Issued, Runs};
use jiff::Timestamp;

use crate::rows::Row;
use crate::seed::{ACTOR, MODEL, POSTURE, PROVIDER, REQUEST_JSON, Seeded, seeded_for};
use crate::support::Fixtures;

/// A pool deep enough that nothing under test clamps against it.
///
/// The settle suites test row SHAPE, and a wallet that ran dry mid-assertion
/// would clamp `charged` and make the ledger disagree with the slice for a
/// reason that has nothing to do with parity.
pub(crate) const DEEP_POOL: i64 = 1_000_000_000_000;

/// The slice every settle assertion prices: one second of runtime.
///
/// Named because three different facts below are the same number and are NOT
/// the same thing — this duration, the rate that prices it, and the nanos it
/// costs. Spelled as literals they would look like one value repeated, which is
/// exactly the reading RULE UFS exists to prevent.
pub(crate) const SLICE_MS: i64 = 1_000;

/// [`SLICE_MS`] as a span, for the instants a suite reports at.
pub(crate) const SLICE: std::time::Duration =
    std::time::Duration::from_millis(SLICE_MS.unsigned_abs());

/// What one [`SLICE_MS`] slice costs at the run fee every run pays.
///
/// Derived rather than written so the assertions read as the arithmetic they
/// are checking; [`run_fee`] rounds a partial nano up, as the rater does.
pub(crate) const SLICE_NANOS: i64 = SLICE_MS * RUN_NANOS_PER_SEC / MS_PER_SEC;

/// One issued, active run with a funded tenant behind it.
///
/// Every test here starts from the same precondition — the assignment has already run —
/// and assembling it inline four times is four chances for the tests to
/// disagree about what "an issued run" means.
pub(crate) struct Held {
    pub(crate) acquired: afd_fleet::run::Acquired,
    pub(crate) fixtures: Fixtures,
    /// The issued run as the work its usage lines name.
    pub(crate) run_key: Uuid7,
    /// What the run's slices are priced against.
    pub(crate) pricing: Pricing,
    pub(crate) runs: Runs,
    pub(crate) runner: Uuid7,
    pub(crate) spare: Uuid7,
    pub(crate) issued: Issued,
    /// The token the issued run carries — what a later reassignment must outrank
    /// for the settle suites to be testing anything.
    pub(crate) fence: Fence,
    pub(crate) fleet: Uuid7,
    pub(crate) tenant: Uuid7,
    pub(crate) turn_id: Uuid7,
    /// When the run was issued, by the database clock.
    pub(crate) now: Timestamp,
}

/// Runs the assignment far enough to leave one active run on one funded fleet.
pub(crate) async fn held() -> Held {
    held_in(Fixtures::create().await).await
}

/// [`held`], over `fixtures`: a private database for a test that breaks a
/// table every other test reads.
pub(crate) async fn held_in(fixtures: Fixtures) -> Held {
    held_turn(fixtures, ACTOR, REQUEST_JSON).await
}

/// One funded native run over this scenario's admitted request and actor.
pub(crate) async fn held_turn(fixtures: Fixtures, actor: &str, request_json: &str) -> Held {
    let Seeded {
        runners: [runner, spare],
        fleet,
        tenant,
        ..
    } = seeded_for::<2>(&fixtures, actor, request_json).await;
    let runs = fixtures.runs();
    let now = fixtures.enrolled_at();
    fixtures.seed_wallet(&tenant, DEEP_POOL).await;

    let acquired = crate::seed::select_fleet(&runs, &runner, &fleet)
        .await
        .expect("the seeded fleet is leasable");
    assert_eq!(
        acquired.opened.received.delivery,
        Delivery::First,
        "a newly held event has no row yet"
    );
    let issued = issue_received(&runs, &runner, &acquired, &tenant, now).await;
    let turn_id = acquired.turn_id.clone();
    let run_key = issued.run_id.clone();
    let pricing = fixtures.pricing(&issued.run_id).await;
    // The issue instant, which issue stamps from the database clock; a slice
    // the suites report is measured from it, as the report's charge is.
    let now = fixtures.metered_since(&fleet).await;

    Held {
        fixtures,
        run_key,
        pricing,
        runs,
        runner,
        spare,
        issued,
        fence: acquired.fence,
        acquired,
        fleet,
        tenant,
        turn_id,
        now,
    }
}

/// A second fleet on `held`'s database with an active run of its own, held by
/// a runner of its own: the neighbour a sweep scoped too wide would also take.
pub(crate) async fn hold_another(held: &Held) -> (Uuid7, Uuid7) {
    let Seeded {
        runners: [runner],
        fleet,
        tenant,
        ..
    } = seeded_for::<1>(&held.fixtures, ACTOR, REQUEST_JSON).await;
    held.fixtures.seed_wallet(&tenant, DEEP_POOL).await;
    let acquired = crate::seed::select_fleet(&held.runs, &runner, &fleet)
        .await
        .expect("the neighbour's fleet is leasable");
    let issued = issue_received(&held.runs, &runner, &acquired, &tenant, held.now).await;
    (issued.run_id, fleet)
}

pub(crate) async fn issue_received(
    runs: &Runs,
    runner: &Uuid7,
    acquired: &afd_fleet::run::Acquired,
    tenant: &Uuid7,
    now: Timestamp,
) -> Issued {
    runs.issue(
        runner,
        acquired,
        Billed {
            tenant_id: tenant,
            posture: POSTURE,
            provider: PROVIDER,
            model: MODEL,
        },
        now,
    )
    .await
    .expect("the run row must be written")
    .expect("the assignment is still held")
}

impl Held {
    /// The target a gateway session holds for this run, read from the run
    /// row as a test has aged it: whether the run is still the live holder
    /// decides whether the frames it forwards count toward delivery timing.
    pub(crate) async fn activity_target(&self) -> afd_fleet::run::activity::Target {
        let (created_at, turn_created_at, live): (
            jiff_sqlx::Timestamp,
            jiff_sqlx::Timestamp,
            bool,
        ) = sqlx::query_as(
            "SELECT l.created_at, l.turn_created_at,
                    l.status = $3 AND l.run_expires_at > statement_timestamp()
                        AND EXISTS (SELECT 1 FROM loops.threads s
                                    WHERE s.id = l.thread_id
                                      AND s.last_runner_id = l.runner_id
                                      AND s.fencing_token = l.fencing_token
                                      AND s.run_expires_at > statement_timestamp())
             FROM loops.runs l WHERE l.id = $1 AND l.runner_id = $2",
        )
        .bind(&self.issued.run_id)
        .bind(&self.runner)
        .bind(afd_state::sql::RUN_STATUS_ACTIVE)
        .fetch_one(
            &mut *self
                .fixtures
                .database
                .acquire()
                .await
                .expect("a pooled connection"),
        )
        .await
        .expect("the held run reads");
        afd_fleet::run::activity::Target {
            fleet_id: self.fleet.clone(),
            turn_id: self.turn_id.clone(),
            run_created_at: created_at.to_jiff(),
            turn_created_at: turn_created_at.to_jiff(),
            lane: af_observability::metrics::label::fleet::DeliveryLane::Chat,
            timing_eligible: live,
            fence: self.fence.as_i64(),
        }
    }
}

/// What the run fee charges for `wall_ms` of runtime, rounded up to the nano.
pub(crate) const fn run_fee(wall_ms: i64) -> i64 {
    (wall_ms * RUN_NANOS_PER_SEC + MS_PER_SEC - 1) / MS_PER_SEC
}

mod plane;
mod post;
mod slices;
pub(crate) use plane::FIXTURE_KEK_HEX;
