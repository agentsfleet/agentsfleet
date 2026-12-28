//! Workspace stream opening over live Postgres and the lane's NATS.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

#[path = "support/fleet_stream_transport.rs"]
mod transport;

#[path = "support/wall_stream_fixture.rs"]
pub(crate) mod fixture;

#[path = "runner_plane/native_opening.rs"]
mod native_opening;

use afd_sse::KIND_ACCESS_REVOKED;
use axum::body::BodyDataStream;

use self::fixture::{Fixture, Wall, data_of, next_chunk, stream_ends};

/// More frames than the bus's per-reader buffer (4,096) holds, so a body
/// nobody reads falls behind and the fan-in reports the gap.
const GAP_FRAMES: usize = 4_300;

/// How many chunks to read looking for the gap and the greeting behind it —
/// a few, in case the first published frames land before the overflow.
const GAP_READS: usize = 8;

/// The pool knobs a deployment sets, spelled here so the refused-read test
/// configures the pool the way an operator can.
const POOL_SIZE_KNOB: &str = "DATABASE_POOL_SIZE_API";
const MIN_POOL_SIZE_KNOB: &str = "DATABASE_MIN_POOL_SIZE_API";
const ACQUIRE_TIMEOUT_KNOB: &str = "DATABASE_ACQUIRE_TIMEOUT_MS";
const ONE_CONNECTION: &str = "1";

/// Under the read's two-second deadline, so the acquire budget refuses the
/// counters read first; long enough that the fixture's own real connects — the
/// seed and the opening, over the lane's TLS — are not refused by it.
const SHORT_ACQUIRE_MS: &str = "1500";

/// A revoked wall says why it is closing, and then nothing follows.
async fn assert_revoked_wall_closes(body: &mut BodyDataStream) {
    let last = next_chunk(body).await;
    assert!(
        last.contains(&format!("event: {KIND_ACCESS_REVOKED}")),
        "a revoked wall says why it is closing: {last}"
    );
    assert!(
        stream_ends(body).await,
        "revoked membership closes the wall"
    );
}

/// A fleet created after the wall opened is announced on the notice its create
/// publishes, and a member removal's notice ends a revoked caller's wall.
#[tokio::test]
async fn a_workspace_stream_announces_its_live_fleet_set() {
    let mut wall = Wall::open(Fixture::create().await).await;
    let second = wall.fixture.seed_second_fleet().await;
    wall.notify_fleets().await;
    let changed = wall.next_of("hello").await;
    assert!(
        changed.contains(&second),
        "the new fleet is announced: {changed}"
    );

    wall.ownership.revoke();
    wall.notify_members().await;
    assert_revoked_wall_closes(&mut wall.body).await;
    wall.close().await;
}

/// A `hello` whose counters read is refused still announces the set — with
/// no figures, never with zeros.
///
/// The pool holds one connection and the test keeps it while a gap asks for a
/// fresh `hello`, so its counters read waits on the pool until the acquire
/// budget refuses it. The set still goes out and the map is empty, so a client
/// leaves what it has standing.
#[tokio::test]
async fn a_hello_whose_counters_read_is_refused_still_announces_the_set() {
    let fixture = Fixture::with_pool(&[
        (POOL_SIZE_KNOB, ONE_CONNECTION),
        (MIN_POOL_SIZE_KNOB, ONE_CONNECTION),
        (ACQUIRE_TIMEOUT_KNOB, SHORT_ACQUIRE_MS),
    ])
    .await;
    let (bus, _server) = afd_bus::test_util::detached().expect("an in-process bus opens");
    let mut wall = Wall::open_over(fixture, bus).await;
    // The one connection, held: the counters read can only wait.
    let held = wall
        .fixture
        .database
        .acquire()
        .await
        .expect("the pool's one connection is free to hold");
    wall.publish(GAP_FRAMES).await;
    wall.next_of("catching_up").await;
    let changed = wall.next_of("hello").await;
    drop(held);

    assert!(
        changed.contains(wall.fixture.fleet.as_str()),
        "the set is announced whether or not it was priced"
    );
    let hello = data_of(&changed);
    assert_eq!(
        hello.pointer("/counters"),
        Some(&serde_json::json!({})),
        "a refused read sends the set without figures, never with zeros: {hello}"
    );
    wall.close().await;
}

/// A gap the server could not carry is followed by a fresh `hello`.
///
/// More frames are published than the fan-in's queue holds while nothing
/// reads the body, so the first thing read back is the `catching_up`, and
/// the second is a `hello` carrying where every fleet stands now — the
/// dropped frames are exactly the ones that moved the counters.
#[tokio::test]
async fn a_gap_is_followed_by_a_fresh_hello_with_the_fleets_counters() {
    // The in-process bus overflows a reader's buffer exactly; a broker's slow
    // consumer notice arrives on its own clock, so it cannot be asserted on.
    let (bus, _server) = afd_bus::test_util::detached().expect("an in-process bus opens");
    let mut wall = Wall::open_over(Fixture::create().await, bus).await;
    wall.publish(GAP_FRAMES).await;

    let mut heard = Vec::new();
    for _ in 0..GAP_READS {
        let chunk = next_chunk(&mut wall.body).await;
        if chunk.contains("event: catching_up") {
            heard.push("catching_up");
            continue;
        }
        if chunk.contains("event: hello") {
            heard.push("hello");
            let hello = data_of(&chunk);
            assert!(
                hello
                    .pointer(&format!(
                        "/counters/{}/events_processed",
                        wall.fixture.fleet
                    ))
                    .is_some(),
                "the hello after a gap carries the fleet's counters: {hello}"
            );
            break;
        }
    }
    assert_eq!(
        heard,
        ["catching_up", "hello"],
        "a gap is announced, then the set is re-announced with its figures"
    );
    wall.close().await;
}

/// A wall reads its caller's access and its set once more right after its notice
/// links open, so a removal or a fleet that landed between the opening reads and the
/// subscriptions is not missed: here, with no notice published at all.
#[tokio::test]
async fn a_wall_re_reads_once_after_its_links_open() {
    let mut wall = Wall::open(Fixture::create().await).await;
    let second = wall.fixture.seed_second_fleet().await;
    let changed = wall.next_of("hello").await;
    assert!(
        changed.contains(&second),
        "a fleet created before the links opened is announced: {changed}"
    );
    wall.close().await;

    let mut wall = Wall::open(Fixture::create().await).await;
    wall.ownership.revoke();
    assert_revoked_wall_closes(&mut wall.body).await;
    wall.close().await;
}

async fn seed_counted_stream_workspace(
    db: &afd_db::Db,
    owner: &afd_db::Db,
) -> (
    af_core::id::Uuid7,
    af_core::id::Uuid7,
    af_core::id::Uuid7,
    String,
    String,
) {
    use afd_db::test_util::{FleetSeed, SEEDED_AT, TenantSeed, UserSeed, WorkspaceSeed, mint_id};

    let (tenant, workspace, fleet_a, fleet_b, user) =
        (mint_id(), mint_id(), mint_id(), mint_id(), mint_id());
    let subject = format!("user_stream_cost_{}", mint_id());
    let token = format!("ak_{}{}", mint_id(), mint_id()).replace('-', "");

    let mut conn = db.acquire().await.expect("api conn");
    TenantSeed::new(&tenant)
        .name("stream-cost")
        .at(SEEDED_AT)
        .insert(&mut *conn)
        .await
        .expect("tenant");
    WorkspaceSeed::new(&workspace, &tenant)
        .name("ws")
        .at(SEEDED_AT)
        .insert(&mut *conn)
        .await
        .expect("workspace");
    UserSeed::new(&user, &tenant, &subject, "stream-cost@example.test")
        .at(SEEDED_AT)
        .insert(&mut *conn)
        .await
        .expect("user");
    for (fleet, name) in [(&fleet_a, "alpha"), (&fleet_b, "beta")] {
        FleetSeed::new(
            fleet,
            &workspace,
            &tenant,
            afd_state::sql::FLEET_STATUS_ACTIVE,
        )
        .name(name)
        .at(SEEDED_AT)
        .insert(&mut *conn)
        .await
        .expect("fleet");
    }
    drop(conn);

    let mut owner_conn = owner.acquire().await.expect("owner conn");
    sqlx::query(
        "INSERT INTO fleet.activity_counters \
           (fleet_id, event_count, budget_used_nanos, created_at, updated_at) \
         VALUES ($1, 5, 12345, now(), now())",
    )
    .bind(&fleet_a)
    .execute(&mut *owner_conn)
    .await
    .expect("seed counters");
    (workspace, fleet_a, fleet_b, subject, token)
}

/// Opening a workspace stream folds the initial `hello` counters into
/// `live_set_with_counters` so connect skips the extra `counters()` round trip,
/// while a subsequent `catching_up` gap still calls `counters()` for fresh figures.
#[tokio::test]
async fn opening_workspace_stream_skips_redundant_hello_counters_query() {
    use afd_auth::scope::{Scope, ScopeSet};
    use afd_db::config::DbRole;
    use afd_db::test_util::statements::{Window, counted_database};
    use futures_util::StreamExt as _;
    use http::{Method, StatusCode};

    let (lane, owner) = counted_database().await;
    let db = lane.open(DbRole::Api, &[]).await;
    let (workspace, fleet_a, fleet_b, subject, token) =
        seed_counted_stream_workspace(&db, &owner).await;

    let (bus, _server) = afd_bus::test_util::detached().expect("in-process bus");
    let router =
        crate::harness::Fleet::live(db.clone(), &subject, ScopeSet::from_scopes(&Scope::ALL))
            .with_live_api_key(&token, &subject)
            .with_owned_workspace(workspace.clone())
            .with_live_bus(bus.clone())
            .router();

    let acq_before = db.acquires();
    let window = Window::open(&owner).await;
    let response = crate::harness::send(
        &router,
        Method::GET,
        &format!("/v1/workspaces/{workspace}/turns/stream"),
        Some(&token),
        "",
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body().into_data_stream();
    let first_chunk = tokio::time::timeout(std::time::Duration::from_secs(2), body.next())
        .await
        .expect("opening hello arrives")
        .expect("stream open")
        .expect("infallible");
    let opening = std::str::from_utf8(&first_chunk).expect("utf-8");
    let ran = window.close().await;
    let open_acquires = db.acquires() - acq_before;

    let hello = data_of(opening);
    assert_eq!(
        hello.pointer(&format!("/counters/{fleet_a}/events_processed")),
        Some(&serde_json::json!(5))
    );
    assert_eq!(
        hello.pointer(&format!("/counters/{fleet_a}/budget_used_nanos")),
        Some(&serde_json::json!("12345"))
    );
    assert_eq!(
        hello.pointer(&format!("/counters/{fleet_b}/events_processed")),
        Some(&serde_json::json!(0))
    );
    assert_eq!(
        ran.calls_containing("fleet.activity_counters"),
        1,
        "connect must read activity_counters once inside live_set_with_counters (acquires={open_acquires}, stmts={:?})",
        ran.statements()
    );
    assert_eq!(
        ran.calls_containing("ANY("),
        0,
        "opening hello must not invoke SELECT_FLEET_COUNTERS_FOR_SET (stmts={:?})",
        ran.statements()
    );

    // Triggering a gap after the opening hello MUST still query fresh counters().
    let gap_window = Window::open(&owner).await;
    let subject_items = afd_bus::Subject::ThreadItems(fleet_a.clone());
    for _ in 0..GAP_FRAMES {
        bus.publish(
            &subject_items,
            r#"{"kind":"chunk","turn_id":"e","text":"live"}"#,
        )
        .await
        .expect("publish");
    }
    for _ in 0..GAP_READS {
        let chunk = next_chunk(&mut body).await;
        if chunk.contains("event: hello") {
            let refreshed = data_of(&chunk);
            assert_eq!(
                refreshed.pointer(&format!("/counters/{fleet_a}/events_processed")),
                Some(&serde_json::json!(5))
            );
            break;
        }
    }
    let gap_ran = gap_window.close().await;
    assert!(
        gap_ran.calls_containing("fleet.activity_counters") >= 1,
        "gap recovery hello must query fresh counters() (stmts={:?})",
        gap_ran.statements()
    );

    drop(body);
    owner.close().await;
    db.close().await;
    lane.cleanup().await;
}
