//! Folded parked-sandbox reconciliation proofs: statement counts, empty/closing lists,
//! cross-runner isolation, and best-effort error handling.

use std::borrow::Cow;

use af_core::{clock, error_code::INTERNAL_DB_QUERY, id::Uuid7, test_util::trace::Capture};
use af_wire::runner::{
    AssignedPolicy, HeartbeatRequest, NetworkPolicy, ParkedFleets, RegisterRequest, SandboxTier,
};
use afd_db::{
    Db,
    test_util::{
        FleetSeed, mint_id,
        statements::{Ran, Window, counted_database},
    },
};
use afd_runner::{
    Beat,
    capacity::authority::{Authority, Confirmed, Decision},
    heartbeat::parked,
};
use garde::Valid;

use super::{fixture::HeartbeatFixture, open_connection, renew::steady_beat};

const ARCHIVED: &str = "archived";
const PARKS_RECONCILE_FAILED: &str = "runner_parks_reconcile_failed";

async fn seed_parked_fleet(
    fixture: &HeartbeatFixture,
    status: &str,
    runner_id: &Uuid7,
    age_secs: i64,
) -> Uuid7 {
    let fleet = mint_id();
    let now = clock::now();
    let mut conn = fixture.db.acquire().await.expect("pooled conn");
    FleetSeed::new(&fleet, &fixture.workspace, &fixture.tenant, status)
        .name(&format!("parked-heartbeat-{fleet}"))
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("seed fleet");
    sqlx::query(
        "INSERT INTO runner.parks (thread_id, runner_id, expires_at, created_at, updated_at) \
         VALUES ($1, $2, clock_timestamp() + interval '5 minutes', \
                 clock_timestamp() - make_interval(secs => $3), \
                 clock_timestamp() - make_interval(secs => $3))",
    )
    .bind(&fleet)
    .bind(runner_id)
    .bind(age_secs)
    .execute(&mut *conn)
    .await
    .expect("seed parked sandbox");
    fleet
}

async fn park_exists(fixture: &HeartbeatFixture, fleet: &Uuid7, runner_id: &Uuid7) -> bool {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM runner.parks WHERE thread_id = $1 AND runner_id = $2)",
    )
    .bind(fleet)
    .bind(runner_id)
    .fetch_one(&mut *fixture.db.acquire().await.expect("pooled conn"))
    .await
    .expect("check park existence")
}

async fn register_peer_runner(fixture: &mut HeartbeatFixture) -> Uuid7 {
    let tag = format!("host-heartbeat-peer-{}", mint_id());
    let enrolled = fixture
        .runners
        .register(
            &RegisterRequest {
                host_id: Cow::Owned(format!("{tag}-host")),
                assigned_policy: AssignedPolicy {
                    durable_tasks_enabled: false,
                    decision_model_id: None,
                    sandbox_tier: SandboxTier::Firecracker,
                    network_policy: NetworkPolicy::AllowAll,
                    registry_allowlist: Vec::new(),
                    worker_count: 2,
                },
                labels: vec![Cow::Borrowed(tag.as_str())],
            },
            "fixture:operator",
            clock::now(),
        )
        .await
        .expect("register peer runner");
    fixture.cleanup.record(
        "DELETE FROM runner.runners WHERE id = $1",
        &enrolled.runner_id,
    );
    enrolled.runner_id
}

async fn prime_steady_connection(fixture: &HeartbeatFixture) -> Confirmed {
    let confirmed = open_connection(fixture, None).await;
    let Decision::Allowed(first) = fixture
        .runners
        .renew_connection(
            &confirmed.authority,
            &steady_beat(),
            None,
            &[],
            clock::now(),
        )
        .await
        .expect("initial steady beat")
    else {
        panic!("initial beat must succeed");
    };
    assert!(first.recovered);
    confirmed
}

async fn counted_beat(
    fixture: &HeartbeatFixture,
    counter: &Db,
    authority: &Authority,
    beat: &HeartbeatRequest<'_>,
    parked_list: Option<&Valid<ParkedFleets<'_>>>,
    expected_statements: u64,
    label: &str,
) -> (Beat, Ran) {
    let acquires_before = fixture.db.acquires();
    let window = Window::open(counter).await;
    let Decision::Allowed(reply) = fixture
        .runners
        .renew_connection(authority, beat, parked_list, &[], clock::now())
        .await
        .expect(label)
    else {
        panic!("{label} must succeed");
    };
    let ran = window.close().await;
    assert_eq!(
        fixture.db.acquires() - acquires_before,
        1,
        "{label} must acquire exactly 1 pooled connection"
    );
    assert_eq!(
        ran.total(),
        expected_statements,
        "{label} must execute {expected_statements} SQL statement(s): {:?}",
        ran.statements()
    );
    (reply, ran)
}

#[tokio::test]
async fn warm_heartbeat_reconciles_parks_in_two_statements() {
    let (lane, counter) = counted_database().await;
    let mut fixture = HeartbeatFixture::create_in_lane(lane, 4).await;
    let confirmed = prime_steady_connection(&fixture).await;

    let peer_runner = register_peer_runner(&mut fixture).await;
    let active = afd_state::sql::FLEET_STATUS_ACTIVE;
    let kept = seed_parked_fleet(&fixture, active, &fixture.runner_id, 30).await;
    let archived = seed_parked_fleet(&fixture, ARCHIVED, &fixture.runner_id, 30).await;
    let stolen = seed_parked_fleet(&fixture, active, &peer_runner, 30).await;
    let dropped_settled = seed_parked_fleet(&fixture, active, &fixture.runner_id, 30).await;
    let dropped_recent = seed_parked_fleet(&fixture, active, &fixture.runner_id, 0).await;

    let proved = parked::prove(ParkedFleets(vec![
        Cow::Borrowed(kept.as_str()),
        Cow::Borrowed(archived.as_str()),
        Cow::Borrowed(stolen.as_str()),
    ]))
    .expect("proved parked list");

    let (reply, ran) = counted_beat(
        &fixture,
        &counter,
        &confirmed.authority,
        &steady_beat(),
        Some(&proved),
        2,
        "warm parked heartbeat",
    )
    .await;

    assert_eq!(
        ran.calls_containing("DELETE FROM runner.parks"),
        1,
        "reconcile_parks CTE must execute once: {:?}",
        ran.statements()
    );
    assert!(reply.heartbeat_expires_at.is_some());

    let mut actual_release = reply.release_parked;
    actual_release.sort();
    let mut expected_release = vec![archived.to_string(), stolen.to_string()];
    expected_release.sort();
    assert_eq!(
        actual_release, expected_release,
        "archived and stolen fleets must be returned for release, kept fleet preserved"
    );

    assert!(park_exists(&fixture, &kept, &fixture.runner_id).await);
    assert!(!park_exists(&fixture, &dropped_settled, &fixture.runner_id).await);
    assert!(park_exists(&fixture, &dropped_recent, &fixture.runner_id).await);
    assert!(park_exists(&fixture, &stolen, &peer_runner).await);

    counter.close().await;
    fixture.cleanup().await;
}

#[tokio::test]
async fn empty_listed_parks_clears_dropped_and_closing_in_two_statements() {
    let (lane, counter) = counted_database().await;
    let fixture = HeartbeatFixture::create_in_lane(lane, 4).await;
    let confirmed = prime_steady_connection(&fixture).await;
    let active = afd_state::sql::FLEET_STATUS_ACTIVE;
    let dropped_settled = seed_parked_fleet(&fixture, active, &fixture.runner_id, 30).await;
    let dropped_recent = seed_parked_fleet(&fixture, active, &fixture.runner_id, 0).await;

    // Non-closing empty list: CTE DELETE executes to completion even with empty unnest($2).
    let (non_closing, _) = counted_beat(
        &fixture,
        &counter,
        &confirmed.authority,
        &steady_beat(),
        None,
        2,
        "empty non-closing beat with DB parks",
    )
    .await;
    assert_eq!(non_closing.release_parked, Vec::<String>::new());
    assert!(!park_exists(&fixture, &dropped_settled, &fixture.runner_id).await);
    assert!(park_exists(&fixture, &dropped_recent, &fixture.runner_id).await);

    // Closing beat with empty list clears even the recent park in one reconcile_parks CTE.
    let closing_beat = HeartbeatRequest {
        closing: true,
        ..steady_beat()
    };
    let (closing_reply, _) = counted_beat(
        &fixture,
        &counter,
        &confirmed.authority,
        &closing_beat,
        None,
        2,
        "closing beat with remaining DB park",
    )
    .await;
    assert_eq!(closing_reply.release_parked, Vec::<String>::new());
    assert!(!park_exists(&fixture, &dropped_recent, &fixture.runner_id).await);

    // Next steady beat has no DB parks and empty list: skips reconcile_parks (1 statement).
    let (steady_reply, _) = counted_beat(
        &fixture,
        &counter,
        &confirmed.authority,
        &steady_beat(),
        None,
        1,
        "steady beat after all parks cleared",
    )
    .await;
    assert_eq!(steady_reply.release_parked, Vec::<String>::new());

    counter.close().await;
    fixture.cleanup().await;
}

#[tokio::test]
async fn park_reconcile_error_is_best_effort_and_logs_warning() {
    let (lane, counter) = counted_database().await;
    let fixture = HeartbeatFixture::create_in_lane(lane, 2).await;
    let confirmed = prime_steady_connection(&fixture).await;
    let fleet = seed_parked_fleet(
        &fixture,
        afd_state::sql::FLEET_STATUS_ACTIVE,
        &fixture.runner_id,
        30,
    )
    .await;
    let proved = parked::prove(ParkedFleets(vec![Cow::Borrowed(fleet.as_str())]))
        .expect("proved parked list");

    // Break the fleets join target in this private database; renew_connection does not touch it.
    let mut owner_conn = counter.acquire().await.expect("owner conn");
    sqlx::query("ALTER TABLE fleet.fleets RENAME TO fleets_moved")
        .execute(&mut *owner_conn)
        .await
        .expect("rename fleet.fleets");
    drop(owner_conn);

    let capture = Capture::install();
    let outcome = fixture
        .runners
        .renew_connection(
            &confirmed.authority,
            &steady_beat(),
            Some(&proved),
            &[],
            clock::now(),
        )
        .await
        .expect("park reconcile error must not fail heartbeat");
    let warned = capture.only(PARKS_RECONCILE_FAILED);
    drop(capture);

    let Decision::Allowed(reply) = outcome else {
        panic!("heartbeat must remain allowed when park reconcile fails");
    };
    assert!(reply.heartbeat_expires_at.is_some());
    assert_eq!(reply.release_parked, Vec::<String>::new());
    assert_eq!(warned.field("error_code"), Some(INTERNAL_DB_QUERY.as_str()));
    assert_eq!(warned.field("runner_id"), Some(fixture.runner_id.as_str()));

    // Restore table name before OwnedRows cleanup deletes the tenant.
    let mut owner_conn = counter.acquire().await.expect("owner conn");
    sqlx::query("ALTER TABLE fleet.fleets_moved RENAME TO fleets")
        .execute(&mut *owner_conn)
        .await
        .expect("restore fleet.fleets");
    drop(owner_conn);

    counter.close().await;
    fixture.cleanup().await;
}
