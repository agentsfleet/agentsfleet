//! Fixture-local pools and buses keep transport faults away from sibling tests.

use std::time::Duration;

use af_wire::report::Outcome;
use afd_api_wire::tail::{FleetCounters, TailFrame, TailRow};

use afd_auth::scope::{Scope, ScopeSet};
use afd_bus::Subject;
use afd_bus::test_util::Server;
use futures_util::StreamExt as _;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::super::{Fixture, SUBJECT};
use crate::harness::{self, Fleet};

pub(super) const DELIVERY_BUDGET: Duration = Duration::from_secs(5);

/// The completed event's stamps, its update a millisecond after its creation.
const TURN_CREATED_AT: jiff::Timestamp = jiff::Timestamp::constant(0, 10_000_000);
const EVENT_UPDATED_AT: jiff::Timestamp = jiff::Timestamp::constant(0, 11_000_000);

/// The sequence a control frame rides.
///
/// Zero, and deliberately not a number from the connection's counter:
/// `hello` is the server talking ABOUT the stream, so burning a sequence
/// on it would leave a gap in the ids a client uses to tell a dropped frame
/// from a control one. Mirrors `afd_sse::frame`'s own `SYNTHETIC_SEQ`.
const HELLO_SEQ: u64 = 0;
const MAX_VIEWERS: usize = 100;

pub(super) struct Watched {
    fixture: Fixture,
    router: axum::Router,
    /// The bus the router streams through, and the one a test publishes on.
    pub(super) bus: afd_bus::Handle,
    /// The bus's broker half, which counts the readers each viewer holds.
    server: Server,
}

impl Watched {
    pub(super) async fn create() -> Self {
        let fixture = Fixture::with_pool(&[
            ("DATABASE_POOL_SIZE_API", "1"),
            ("DATABASE_MIN_POOL_SIZE_API", "1"),
        ])
        .await;
        fixture.seed().await;
        let (bus, server) =
            afd_bus::test_util::detached().expect("an in-process bus opens no socket");
        let router = Fleet::live(
            fixture.database.clone(),
            SUBJECT,
            ScopeSet::from_scopes(&Scope::ALL),
        )
        .with_owned_workspace(fixture.workspace.clone())
        .with_stream_capacity(bus.clone(), MAX_VIEWERS)
        .router();
        Self {
            fixture,
            router,
            bus,
            server,
        }
    }

    pub(super) const fn database(&self) -> &afd_db::Db {
        &self.fixture.database
    }

    fn subject(&self) -> Subject {
        Subject::ThreadItems(self.fixture.fleet.clone())
    }

    /// How many viewers hold a subscription on the fleet's tail right now.
    pub(super) fn readers(&self) -> usize {
        self.server.readers(&self.subject())
    }

    fn events_path(&self) -> String {
        format!(
            "/v1/workspaces/{}/fleets/{}/turns",
            self.fixture.workspace, self.fixture.fleet
        )
    }

    pub(super) async fn open(&self) -> axum::body::BodyDataStream {
        let response = harness::send(
            &self.router,
            Method::GET,
            &format!("{}/stream", self.events_path()),
            Some(&self.fixture.token),
            "",
        )
        .await;
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "the admitted stream opens"
        );
        assert_eq!(
            response
                .headers()
                .get(http::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("text/event-stream")
        );
        response.into_body().into_data_stream()
    }

    /// Reads each body's opening frames. The route subscribes before it
    /// answers, so a body handed back by [`Self::open`] already receives what
    /// the bus publishes next.
    pub(super) async fn ready(&self, bodies: &mut [axum::body::BodyDataStream]) {
        for body in bodies {
            // The route announces itself before any activity, so every body
            // opens with `hello`. Asserted rather than skipped: a fixture that
            // silently swallowed a frame would hide the opening frame going
            // missing, and the opening frame is what tells a client watching a
            // quiet fleet that its subscription attached.
            assert_frame(
                &next_frame(body).await,
                HELLO_SEQ,
                &json!({
                    "kind": "hello",
                    "fleet_ids": [&self.fixture.fleet],
                    "counters": {},
                    "keep_alive_ms": afd_sse::KEEP_ALIVE_INTERVAL.as_millis(),
                }),
            );
            // Then one `catching_up`, so the client backfills whatever was
            // published before its interest reached the publisher.
            // Still sequence zero: control frames are the server talking about
            // the stream, so they spend no activity number.
            assert_frame(
                &next_frame(body).await,
                HELLO_SEQ,
                &json!({"kind":"catching_up","dropped":0}),
            );
        }
    }

    pub(super) async fn publish(&self, payload: &Value) {
        self.bus
            .publish(&self.subject(), &payload.to_string())
            .await
            .expect("publish succeeds");
    }

    pub(super) async fn commit_without_publish(&self) -> String {
        let turn_id = afd_db::test_util::mint_id();
        sqlx::query(
            "INSERT INTO thread.turns \
            (thread_id, workspace_id, id, actor, kind, status, request_json, \
             answer_text, token_count, wall_ms, opened_at, settled_at, created_at, updated_at) \
            VALUES ($1, $2, $3, 'steer:api', 'chat', $4, \
                    '{}', 'recovered answer', 7, 12, \
                    '1970-01-01T00:00:00.010Z', '1970-01-01T00:00:00.011Z', \
                    '1970-01-01T00:00:00.010Z', '1970-01-01T00:00:00.011Z')",
        )
        .bind(&self.fixture.fleet)
        .bind(&self.fixture.workspace)
        .bind(&turn_id)
        .bind(Outcome::Processed.as_str())
        .execute(
            self.database()
                .acquire()
                .await
                .expect("durable write")
                .as_mut(),
        )
        .await
        .expect("the history row commits without publishing");
        turn_id.into()
    }

    pub(super) async fn history(&self) -> Value {
        let response = harness::send(
            &self.router,
            Method::GET,
            &format!("{}?limit=20", self.events_path()),
            Some(&self.fixture.token),
            "",
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        harness::json_body(response).await
    }

    pub(super) async fn cleanup(self) {
        drop(self.router);
        self.fixture.cleanup().await;
    }
}

/// The next whole SSE event, read to the blank line that ends it.
///
/// Reads chunks rather than one: an event's payload is written from the
/// buffer every viewer shares, so it arrives in several body chunks, and
/// chunk boundaries carry no meaning on the wire — an `EventSource` or the
/// CLI's reader parses the byte stream to the blank line the same way.
pub(super) async fn next_frame(body: &mut axum::body::BodyDataStream) -> String {
    let mut event = String::new();
    while !event.ends_with("\n\n") {
        let bytes = tokio::time::timeout(DELIVERY_BUDGET, body.next())
            .await
            .expect("frame delivered within budget")
            .expect("stream stays open")
            .expect("infallible SSE body");
        event.push_str(std::str::from_utf8(&bytes).expect("SSE is UTF-8"));
    }
    event
}

pub(super) fn assert_frame(frame: &str, sequence: u64, payload: &Value) {
    let field = |name: &str| {
        frame
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .map(str::trim)
    };
    assert_eq!(field("id:"), Some(sequence.to_string().as_str()));
    assert_eq!(field("event:"), payload.get("kind").and_then(Value::as_str));
    let decoded: Value =
        serde_json::from_str(field("data:").expect("frame data")).expect("JSON payload");
    assert_eq!(&decoded, payload);
}

/// The activity bridge's private `Published::Chunk` names the pub/sub kind;
/// `ActivityFrame::FleetResponseChunk` names a different runner HTTP payload.
pub(super) fn chunk(turn_id: &str, text: &str) -> Value {
    const CHUNK_KIND: &str = "chunk";
    json!({"kind": CHUNK_KIND, "turn_id": turn_id, "text": text})
}

pub(super) fn completion(turn_id: &str) -> Value {
    serde_json::to_value(TailFrame::TurnComplete {
        event: Box::new(TailRow {
            turn_id: turn_id.into(),
            actor: "steer:api".into(),
            event_type: "chat".into(),
            status: Outcome::Processed.as_str().into(),
            tokens: Some(7),
            wall_ms: Some(12),
            failure_label: None,
            failure_detail: None,
            resumes_turn_id: None,
            created_at: TURN_CREATED_AT,
            updated_at: EVENT_UPDATED_AT,
            cost_nanos: None,
            durable_task_id: None,
            durable_task_title: None,
        }),
        final_reply: None,
        fleet_status: afd_state::FleetStatus::Active.as_str().into(),
        pending_approvals: 0,
        counters: Some(FleetCounters {
            events_processed: 3,
            budget_used_nanos: 21,
        }),
    })
    .expect("the canonical completion frame serializes")
}
