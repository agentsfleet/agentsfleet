//! Seeding one fleet that holds one event, with runners enrolled against it.
//!
//! The composite keys require matching fleet, workspace and tenant rows.
//! Each runner carries its fleet's placement tag to isolate parallel tests.
#![expect(
    clippy::expect_used,
    reason = "test support: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;
use af_wire::runner::{HeartbeatRequest, NetworkPolicy, ParkedFleets, SandboxTier};
use afd_db::test_util::mint_id;
use afd_fleet::run::{Acquired, Runs};
use afd_runner::heartbeat::parked::prove;

use crate::requests::{capable, enrolment_tagged, placement_tag};
use crate::support::Fixtures;

/// A fleet, workspace and tenant nothing else in the lane will name.
///
/// Fresh identifiers isolate rows in the shared test database.
pub(crate) fn unique_ids() -> (Uuid7, Uuid7, Uuid7) {
    (mint_id(), mint_id(), mint_id())
}

/// The actor every seeded event carries.
pub(crate) const ACTOR: &str = "fixture:steer";

/// The event type every seeded event carries.
pub(crate) const EVENT_TYPE: &str = "steer";

/// The body every seeded event carries.
pub(crate) const REQUEST_JSON: &str = "{\"prompt\":\"fixture\"}";

/// The billing posture an issued fixture run records.
pub(crate) const POSTURE: &str = "platform";

/// The provider an issued fixture run records.
pub(crate) const PROVIDER: &str = "anthropic";

/// The model an issued fixture run records.
pub(crate) const MODEL: &str = "claude-fixture";

/// What one seeded fleet hands back.
///
/// A struct rather than a tuple: four values of which three are `String` is
/// exactly the shape where a caller silently binds them in the wrong order.
pub(crate) struct Seeded<const N: usize> {
    /// The enrolled runners, ready to destructure.
    pub(crate) runners: [Uuid7; N],
    /// The LOGICAL event id the fixture admitted under.
    ///
    /// `Acquired::turn_id`, the `thread.turns` id and `billing.usage_events` share it.
    pub(crate) turn_id: Uuid7,
    /// The fleet holding the event.
    pub(crate) fleet: Uuid7,
    /// Its billing tenant.
    pub(crate) tenant: Uuid7,
}

/// A fleet with one turn and `N` enrolled runners.
pub(crate) async fn seeded<const N: usize>(fixtures: &Fixtures) -> Seeded<N> {
    seeded_for(fixtures, ACTOR, REQUEST_JSON).await
}

/// A fleet turn with the actor and complete request this scenario owns.
pub(crate) async fn seeded_for<const N: usize>(
    fixtures: &Fixtures,
    actor: &str,
    request_json: &str,
) -> Seeded<N> {
    let (fleet, workspace, tenant, runners) = seeded_parts::<N>(fixtures).await;
    let turn_id = crate::queue::enqueue(
        &fixtures.database,
        &fleet,
        &workspace,
        actor,
        EVENT_TYPE,
        request_json,
        fixtures.enrolled_at(),
    )
    .await;
    Seeded {
        runners,
        turn_id,
        fleet,
        tenant,
    }
}

/// `runner`'s first beat, carrying the capability report a real host sends
/// before it polls.
///
/// A host that has never reported reads degraded, and a degraded host may
/// be assigned nothing; without this beat every seeded runner would be refused at
/// issue for a reason no run test is about.
pub(crate) async fn reports_capable(fixtures: &Fixtures, runner: &Uuid7) {
    let request = HeartbeatRequest {
        capability_report: Some(capable()),
        selftest: None,
        parked: ParkedFleets(Vec::new()),
        closing: false,
        host: af_wire::runner::HostFacts::default(),
    };
    let parked = prove(request.parked.clone());
    fixtures
        .runners()
        .heartbeat(runner, &request, parked.as_ref(), fixtures.enrolled_at())
        .await
        .expect("the first beat lands");
}

/// The fleet and its runners, before any turn.
///
/// Split out of [`seeded`] because an ordering test chooses when to admit rows,
/// and [`seeded`] admits one
/// before it returns.
pub(crate) async fn seeded_parts<const N: usize>(
    fixtures: &Fixtures,
) -> (Uuid7, Uuid7, Uuid7, [Uuid7; N]) {
    let (fleet, workspace, tenant) = unique_ids();
    // One tag per seeded fleet, carried by its own runners and nobody else's:
    // see `Fixtures::seed_fleet` on why the assignment pass needs it.
    let tag = placement_tag(&fleet);
    fixtures.seed_fleet(&fleet, &workspace, &tenant, &tag).await;
    let mut runners = Vec::with_capacity(N);
    for _ in 0..N {
        let request = enrolment_tagged(
            SandboxTier::Firecracker,
            NetworkPolicy::AllowListEgress,
            1,
            &tag,
        );
        let enrolled = fixtures
            .runners()
            .register(
                &request,
                "fixture:platform-operator",
                fixtures.enrolled_at(),
            )
            .await
            .expect("enrolment must succeed");
        reports_capable(fixtures, &enrolled.runner_id).await;
        runners.push(enrolled.runner_id);
    }
    (
        fleet,
        workspace,
        tenant,
        runners
            .try_into()
            .expect("N enrolments produce exactly N identifiers"),
    )
}

/// One serving poll, prioritizing this fixture's fleet among held fleets.
pub(crate) async fn select_fleet(runs: &Runs, runner: &Uuid7, fleet: &Uuid7) -> Option<Acquired> {
    let named = [fleet.clone()];
    let acquired = runs
        .select(runner, &named)
        .await
        .expect("serving selection");
    if let Some(acquired) = &acquired {
        assert_eq!(&acquired.fleet_id, fleet);
    }
    acquired
}
