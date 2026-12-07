//! The workspace stream's live fixture: a seeded tenant, workspace and fleet,
//! the stream opened on them, and SSE events read whole.
//!
//! Split from `integration_fleet_streams.rs` by concern, so the wall's tick
//! tests share it rather than copying it.

use std::time::Duration;

use af_core::id::Uuid7;
use afd_auth::credential::Presented;
use afd_auth::directory::Digest;
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{
    ApiKeySeed, FleetSeed, SEEDED_AT, TenantSeed, TestDatabase, WorkspaceSeed, mint_id,
};
use futures_util::StreamExt as _;
use http::{Method, StatusCode};

use afd_auth::scope::{Scope, ScopeSet};
use afd_bus::Subject;
use axum::body::BodyDataStream;

use crate::harness::{Fleet, OneWorkspace, send};

/// How long a quiet stream is watched to show it says nothing.
const QUIET: Duration = Duration::from_millis(1_500);

/// A frame of activity, as the runner's chunk publishes it.
const CHUNK: &str = r#"{"kind":"chunk","turn_id":"e","text":"live"}"#;

/// The subject the fixture's workspace and key are created by.
pub(crate) const SUBJECT: &str = "user_live_workspace_stream";

pub(crate) async fn open_stream(router: &axum::Router, fixture: &Fixture) -> BodyDataStream {
    let response = send(
        router,
        Method::GET,
        &format!("/v1/workspaces/{}/turns/stream", fixture.workspace.as_str()),
        Some(&fixture.token),
        "",
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("text/event-stream")
    );

    let mut body = response.into_body().into_data_stream();
    let chunk = tokio::time::timeout(Duration::from_secs(2), body.next())
        .await
        .expect("the opening announcement is immediate")
        .expect("the stream stays open")
        .expect("the SSE body is infallible");
    let opening = std::str::from_utf8(&chunk).expect("SSE is UTF-8");
    assert!(opening.contains("event: hello"));
    assert!(opening.contains(fixture.fleet.as_str()));
    announces_counters(opening, fixture).await;
    body
}

/// The opening `hello` says where each fleet stands, read fresh for it: a
/// fleet that has never run answers with zeros rather than being left out.
async fn announces_counters(opening: &str, fixture: &Fixture) {
    let data = opening
        .lines()
        .find_map(|line| line.strip_prefix("data:"))
        .expect("the hello carries a data line");
    let hello: serde_json::Value = serde_json::from_str(data.trim()).expect("the hello is JSON");
    let counters = afd_turns::view::fleet_counters(&fixture.database, &fixture.fleet)
        .await
        .expect("the counters read back");
    assert_eq!(
        hello.pointer(&format!("/counters/{}/events_processed", fixture.fleet)),
        Some(&serde_json::json!(counters.events_processed)),
        "the hello carries the fleet's event count: {hello}"
    );
    assert_eq!(
        hello.pointer(&format!("/counters/{}/budget_used_nanos", fixture.fleet)),
        Some(&serde_json::json!(counters.budget_used_nanos.to_string())),
        "spend travels as a decimal string, as every nanos amount does: {hello}"
    );
    assert_eq!(
        hello.pointer("/keep_alive_ms"),
        Some(&serde_json::json!(afd_sse::KEEP_ALIVE_INTERVAL.as_millis())),
        "the hello advertises the server's keep-alive interval in milliseconds: {hello}"
    );
}

/// The next whole SSE event, read to the blank line that ends it: an activity
/// event arrives in several body chunks, and chunk boundaries carry no
/// meaning to an SSE client.
pub(crate) async fn next_chunk(body: &mut BodyDataStream) -> String {
    let mut event = String::new();
    while !event.ends_with("\n\n") {
        let chunk = tokio::time::timeout(Duration::from_secs(2), body.next())
            .await
            .expect("the expected wall transition is prompt")
            .expect("the stream stays open for the transition")
            .expect("the SSE body is infallible");
        event.push_str(std::str::from_utf8(&chunk).expect("SSE is UTF-8"));
    }
    event
}

pub(crate) async fn stream_ends(body: &mut BodyDataStream) -> bool {
    for _frame in 0..3 {
        match body.next().await {
            None => return true,
            Some(Ok(_heartbeat)) => {}
            Some(Err(_infallible)) => return false,
        }
    }
    false
}

pub(crate) struct Fixture {
    pub(crate) lane: TestDatabase,
    pub(crate) database: Db,
    pub(crate) tenant: Uuid7,
    pub(crate) workspace: Uuid7,
    pub(crate) fleet: Uuid7,
    pub(crate) key: Uuid7,
    pub(crate) token: String,
}

impl Fixture {
    pub(crate) async fn create() -> Self {
        Self::with_pool(&[]).await
    }

    pub(crate) async fn with_pool(settings: &[(&str, &str)]) -> Self {
        let lane = TestDatabase::shared();
        let token_bits = format!("{}{}", mint_id(), mint_id()).replace('-', "");
        Self {
            database: lane.open(DbRole::Api, settings).await,
            tenant: mint_id(),
            workspace: mint_id(),
            fleet: mint_id(),
            key: mint_id(),
            token: format!("agt_t{token_bits}"),
            lane,
        }
    }

    pub(crate) async fn seed(&self) {
        let digest = Digest::of(&Presented::new(&self.token).expect("the token is valid"));
        let mut connection = self.database.acquire().await.expect("an API connection");
        TenantSeed::new(&self.tenant)
            .name("Workspace stream")
            .at(SEEDED_AT)
            .insert(&mut *connection)
            .await
            .expect("the tenant seeds");
        WorkspaceSeed::new(&self.workspace, &self.tenant)
            .name("stream")
            .at(SEEDED_AT)
            .insert(&mut *connection)
            .await
            .expect("the workspace seeds");
        ApiKeySeed::new(&self.key, &self.tenant, digest.as_str(), SUBJECT)
            .at(SEEDED_AT)
            .insert(&mut *connection)
            .await
            .expect("the authenticated workspace seeds");
        FleetSeed::new(
            &self.fleet,
            &self.workspace,
            &self.tenant,
            afd_state::sql::FLEET_STATUS_ACTIVE,
        )
        .name("streamed")
        .at(SEEDED_AT)
        .insert(&mut *connection)
        .await
        .expect("the live fleet seeds");
    }

    pub(crate) async fn seed_second_fleet(&self) -> String {
        let fleet = mint_id();
        let mut connection = self.database.acquire().await.expect("an API connection");
        FleetSeed::new(
            &fleet,
            &self.workspace,
            &self.tenant,
            afd_state::sql::FLEET_STATUS_ACTIVE,
        )
        .name("streamed-second")
        .at(jiff::Timestamp::constant(0, 2_000_000))
        .insert(&mut *connection)
        .await
        .expect("the second live fleet seeds");
        fleet.into()
    }

    pub(crate) async fn cleanup(self) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        sqlx::query("DELETE FROM identity.tenants WHERE id = $1")
            .bind(&self.tenant)
            .execute(&mut *connection)
            .await
            .expect("the scoped fixture cleans up");
        drop(connection);
        drop(self.database);
        self.lane.cleanup().await;
    }
}

/// One live workspace stream and what drives it.
pub(crate) struct Wall {
    pub(crate) fixture: Fixture,
    pub(crate) ownership: OneWorkspace,
    /// The bus the wall's router streams through, and the one a test publishes on.
    pub(crate) bus: afd_bus::Handle,
    pub(crate) body: BodyDataStream,
}

impl Wall {
    /// The wall over its own namespace of the lane's NATS: another suite's bus
    /// booting gaps every subscription on the shared subjects, and a wall that
    /// asserts it stays quiet must not hear it.
    pub(crate) async fn open(fixture: Fixture) -> Self {
        let namespace = format!("wall-{}", fixture.workspace.as_str().replace('-', ""));
        let bus = afd_bus::test_util::lane_in(&namespace)
            .await
            .expect("the lane's NATS: run through make test-integration-rustd");
        Self::open_over(fixture, bus).await
    }

    /// The same wall over `bus`, for a test that must control delivery, such
    /// as overflowing a reader's buffer exactly.
    pub(crate) async fn open_over(fixture: Fixture, bus: afd_bus::Handle) -> Self {
        fixture.seed().await;
        let fleet = Fleet::live(
            fixture.database.clone(),
            SUBJECT,
            ScopeSet::from_scopes(&Scope::ALL),
        )
        .with_owned_workspace(fixture.workspace.clone())
        .with_live_bus(bus.clone());
        let ownership = fleet.ownership();
        let body = open_stream(&fleet.router(), &fixture).await;
        Self {
            fixture,
            ownership,
            bus,
            body,
        }
    }

    /// Publishes `count` frames. The future owns its bus handle rather than
    /// borrowing the wall, whose body stream is not `Sync`, so it stays `Send`.
    pub(crate) fn publish(&self, count: usize) -> impl Future<Output = ()> + Send + use<> {
        let bus = self.bus.clone();
        let subject = Subject::ThreadItems(self.fixture.fleet.clone());
        async move {
            for _ in 0..count {
                bus.publish(&subject, CHUNK)
                    .await
                    .expect("the frame publishes");
            }
        }
    }

    /// Publishes the notice a fleet create or delete publishes after its commit.
    /// The future owns its bus handle, as [`Wall::publish`]'s does, so it stays `Send`.
    pub(crate) fn notify_fleets(&self) -> impl Future<Output = ()> + Send + use<> {
        let (bus, subject) = (
            self.bus.clone(),
            Subject::Fleets(self.fixture.workspace.clone()),
        );
        async move {
            bus.publish(&subject, "")
                .await
                .expect("the notice publishes");
        }
    }

    /// Publishes the notice a member removal publishes after its commit.
    pub(crate) fn notify_members(&self) -> impl Future<Output = ()> + Send + use<> {
        let (bus, subject) = (
            self.bus.clone(),
            Subject::Members(self.fixture.tenant.clone()),
        );
        async move {
            bus.publish(&subject, "")
                .await
                .expect("the notice publishes");
        }
    }

    /// The wall says nothing for a while.
    pub(crate) async fn stays_quiet(&mut self) {
        let deadline = tokio::time::Instant::now() + QUIET;
        while let Ok(event) = tokio::time::timeout_at(deadline, next_chunk(&mut self.body)).await {
            assert!(
                is_heartbeat(&event),
                "the wall said nothing but heartbeats: {event}"
            );
        }
    }

    /// The next event whose kind is `kind`, skipping activity and the
    /// heartbeats a stream sends whenever its clock passes the interval.
    pub(crate) async fn next_of(&mut self, kind: &str) -> String {
        loop {
            let event = next_chunk(&mut self.body).await;
            if event.contains(&format!("event: {kind}")) {
                return event;
            }
            assert!(
                event.contains("event: chunk") || is_heartbeat(&event),
                "only activity and heartbeats in between: {event}"
            );
        }
    }

    pub(crate) async fn close(self) {
        drop(self.body);
        self.fixture.cleanup().await;
    }
}

/// Whether `event` is the keep-alive a quiet stream sends on its own clock.
fn is_heartbeat(event: &str) -> bool {
    event.contains(&format!("event: {}", afd_sse::HEARTBEAT_EVENT))
}

/// The JSON on an event's `data:` line.
pub(crate) fn data_of(event: &str) -> serde_json::Value {
    let data = event
        .lines()
        .find_map(|line| line.strip_prefix("data:"))
        .expect("the event carries a data line");
    serde_json::from_str(data.trim()).expect("the event's data is JSON")
}
