//! What the runner schedules suites share: a booted daemon with native
//! PostgreSQL scheduling, its run taken, and the rows a case seeds or reads
//! directly.
//!
//! Split from the suites by concern (RULE FLL): each suite file holds one
//! family of cases, and this holds the run they all act under.
#![allow(
    dead_code,
    reason = "test support: shared by several suites, each using a subset"
)]
#![expect(
    clippy::expect_used,
    reason = "test support: an unmet precondition should fail the test loudly"
)]

use std::sync::atomic::{AtomicU64, Ordering};

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_cron::{ACTOR_PREFIX, Source};
use agentsfleetd::supervisor::Supervisor;
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::Row as _;

use crate::e2e::{Scenario, scenario_with};
use crate::e2e_seed::seed_fleet;
use crate::tail::run;
use crate::verbs::send;
use crate::wire::report_body;

/// The expression and zone every created schedule here fires on.
pub(crate) const WEEKLY: &str = "0 9 * * 1";
/// See [`WEEKLY`].
pub(crate) const KOLKATA: &str = "Asia/Kolkata";

/// A schedule row as a case seeds it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Seeded<'a> {
    pub(crate) source: Source,
    pub(crate) desired_status: &'a str,
    pub(crate) once: bool,
}

impl Seeded<'_> {
    /// An active, recurring row of `source`.
    pub(crate) const fn active(source: Source) -> Self {
        Self {
            source,
            desired_status: "active",
            once: false,
        }
    }
}

/// A booted daemon with native PostgreSQL scheduling; no run is taken.
pub(crate) async fn scheduling(supervisor: &mut Supervisor) -> Scenario {
    scenario_with(supervisor, None, &[]).await
}

/// How many schedules of `source` `scene`'s fleet holds, or of any source.
pub(crate) async fn schedules_held(scene: &Scenario, source: Option<Source>) -> i64 {
    let statement = match source {
        Some(_) => "SELECT count(*) FROM fleet.schedules WHERE fleet_id = $1 AND source = $2",
        None => "SELECT count(*) FROM fleet.schedules WHERE fleet_id = $1 AND $2 = ''",
    };
    let mut connection = (scene.booted.database.acquire())
        .await
        .expect("a connection");
    sqlx::query(statement)
        .bind(&scene.fleet)
        .bind(source.map_or("", Source::as_str))
        .fetch_one(&mut *connection)
        .await
        .expect("the count runs")
        .try_get(0)
        .expect("an integer")
}

/// A booted daemon with its run taken.
pub(crate) struct Assigned {
    pub(crate) scene: Scenario,
    pub(crate) http: reqwest::Client,
    pub(crate) run_id: Uuid7,
    pub(crate) fence: u64,
}

/// The second fleet's name: one name per workspace, and the scenario's own
/// fleet holds [`crate::e2e_seed::FLEET_NAME`].
const OTHER_FLEET_NAME: &str = "e2e-other-fleet";

impl Assigned {
    pub(crate) async fn boot(supervisor: &mut Supervisor) -> Self {
        let scene = scheduling(supervisor).await;
        #[expect(
            clippy::disallowed_methods,
            reason = "a plain client calls the daemon this test booted; a proxy rule and a deadline are not what the test proves"
        )]
        let http = reqwest::Client::new();
        let (run_id, fence) = run(&scene).await;
        let run_id = Uuid7::parse(&run_id).expect("the daemon answers a canonical run id");
        Self {
            scene,
            http,
            run_id,
            fence,
        }
    }

    /// `path` under this run's schedules collection.
    pub(crate) fn path(&self, tail: &str) -> String {
        format!("/v1/runners/me/runs/{}/schedules{tail}", self.run_id)
    }

    /// The fence as a read's or a delete's query.
    pub(crate) fn fenced(&self, tail: &str) -> String {
        format!("{}?fencing_token={}", self.path(tail), self.fence)
    }

    /// The fence as a write's body, naming a fresh call's item.
    pub(crate) fn fence_body(&self) -> Value {
        itemized(json!({"fencing_token": self.fence}))
    }

    pub(crate) async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> (u16, Value) {
        let response = send(&self.http, &self.scene, method, path, body).await;
        let status = response.status().as_u16();
        let bytes = response.bytes().await.expect("the body is readable");
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, body)
    }

    /// Creates a schedule under this run's fence, answering the status and
    /// the body.
    pub(crate) async fn create(&self, once: bool) -> (u16, Value) {
        let body = itemized(json!({"fencing_token": self.fence, "cron": WEEKLY,
                                   "timezone": KOLKATA, "message": "weekly check", "once": once}));
        self.call(Method::POST, &self.path(""), Some(&body)).await
    }

    /// Settles the held run, so the fleet takes its next event.
    pub(crate) async fn settle(&self) {
        let report = report_body(self.run_id.as_str(), &self.scene.turn_id, self.fence);
        let reported = crate::wire::report(&self.scene, &report).await;
        assert!(reported.is_ok(), "native report refused: {reported:?}");
    }

    /// Runs `schedule` now under this run's fence.
    pub(crate) async fn run_now(&self, schedule: &str) -> (u16, Value) {
        let runs = self.path(&format!("/{schedule}/runs"));
        self.call(Method::POST, &runs, Some(&self.fence_body()))
            .await
    }

    /// How many schedules of `source` the fleet holds, or of any source.
    pub(crate) async fn held(&self, source: Option<Source>) -> i64 {
        schedules_held(&self.scene, source).await
    }

    /// How many active native timers back `schedule`.
    pub(crate) async fn timers(&self, schedule: &str) -> i64 {
        let schedule = Uuid7::parse(schedule).expect("a schedule id is a canonical UUIDv7");
        let mut connection = self.connection().await;
        sqlx::query_scalar(
            "SELECT count(*) FROM loops.timers \
             WHERE schedule_id = $1 AND cancelled_at IS NULL AND fired_at IS NULL",
        )
        .bind(&schedule)
        .fetch_one(&mut *connection)
        .await
        .expect("the timer count runs")
    }

    /// Writes a schedule straight into the table, as a person's surface or
    /// an earlier run would have.
    pub(crate) async fn seed(&self, source: Source) -> String {
        self.seed_row(&self.scene.fleet, Seeded::active(source))
            .await
    }

    /// Writes `row` for `fleet` straight into the table.
    pub(crate) async fn seed_row(&self, fleet: &Uuid7, row: Seeded<'_>) -> String {
        let now = af_core::clock::now();
        let id = Entropy::new().uuid7(now).expect("an identifier");
        let mut connection = self.connection().await;
        sqlx::query(
            "INSERT INTO fleet.schedules (id, fleet_id, source, \
             cron_expression, timezone, message, once, exact_timing, max_iterations, daemon, \
             desired_status, resource_version, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, 'UTC', 'seeded', $5, FALSE, NULL, TRUE, \
             $6, 1, now(), now())",
        )
        .bind(&id)
        .bind(fleet)
        .bind(row.source.as_str())
        .bind(WEEKLY)
        .bind(row.once)
        .bind(row.desired_status)
        .execute(&mut *connection)
        .await
        .expect("the seeded schedule inserts");
        id.as_str().to_owned()
    }

    /// A second fleet in this scenario's workspace, for cross-fleet cases;
    /// [`Self::finish_with`] retires it.
    pub(crate) async fn other_fleet(&self) -> Uuid7 {
        let now = af_core::clock::now();
        let fleet = Entropy::new().uuid7(now).expect("an identifier");
        seed_fleet(
            &self.scene.booted,
            &fleet,
            OTHER_FLEET_NAME,
            &self.scene.workspace,
            &self.scene.tenant,
            now,
        )
        .await;
        fleet
    }

    /// Runs one statement against this scenario's fleet, `$1` its id.
    pub(crate) async fn on_fleet(&self, statement: &'static str) {
        let mut connection = self.connection().await;
        sqlx::query(statement)
            .bind(&self.scene.fleet)
            .execute(&mut *connection)
            .await
            .expect("the fixture statement runs");
    }

    /// Moves the fleet's live sequence past this run's, as a reassignment does.
    pub(crate) async fn supersede(&self) {
        self.on_fleet(
            "UPDATE loops.threads SET fencing_token = fencing_token + 1 WHERE fleet_id = $1",
        )
        .await;
    }

    /// Records that a schedule's fire woke the held event, as a native
    /// timer fire's turn would.
    pub(crate) async fn run_woken_by_schedule(&self) {
        let mut connection = self.connection().await;
        sqlx::query(
            "UPDATE loops.active_turns SET actor = $2 \
             WHERE id = (SELECT turn_id FROM loops.runs WHERE id = $1)",
        )
        .bind(&self.run_id)
        .bind(format!(
            "{ACTOR_PREFIX}0195b4ba-8d3a-7000-8abc-00000000c401"
        ))
        .execute(&mut *connection)
        .await
        .expect("the run's actor moves");
    }

    /// How many fires the ledger admitted under `schedule`'s actor.
    pub(crate) async fn admitted(&self, schedule: &str) -> i64 {
        let mut connection = self.connection().await;
        sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM loops.active_turns \
                      WHERE workspace_id = $1 AND actor = $2 AND producer IS NOT NULL) \
                  + (SELECT count(*) FROM loops.done_turns \
                      WHERE workspace_id = $1 AND actor = $2 AND producer IS NOT NULL)",
        )
        .bind(&self.scene.workspace)
        .bind(format!("{ACTOR_PREFIX}{schedule}"))
        .fetch_one(&mut *connection)
        .await
        .expect("the ledger answers")
    }

    /// A pooled connection to the lane's database.
    pub(crate) async fn connection(&self) -> sqlx::pool::PoolConnection<sqlx::Postgres> {
        self.scene
            .booted
            .database
            .acquire()
            .await
            .expect("a connection")
    }

    pub(crate) async fn finish(self, supervisor: Supervisor) {
        supervisor.shutdown().await;
        self.scene.cleanup().await;
    }

    /// [`Self::finish`], retiring `other` first.
    pub(crate) async fn finish_with(self, supervisor: Supervisor, other: &Uuid7) {
        crate::e2e_retire::retire_fleet(&self.scene.booted, other).await;
        self.finish(supervisor).await;
    }
}

/// The next call number a request of this suite names: each call is its own
/// item, so no two requests share one and a retry is never assumed.
static CALLS: AtomicU64 = AtomicU64::new(1);

/// `body`, naming a fresh call's item: a minted id and a call number no
/// other request of the suite takes.
pub(crate) fn itemized(mut body: Value) -> Value {
    let item_id = Entropy::new()
        .uuid7(af_core::clock::now())
        .expect("an identifier");
    if let Some(fields) = body.as_object_mut() {
        fields.insert("item_id".to_owned(), json!(item_id));
        fields.insert(
            "call_number".to_owned(),
            json!(CALLS.fetch_add(1, Ordering::Relaxed)),
        );
    }
    body
}
