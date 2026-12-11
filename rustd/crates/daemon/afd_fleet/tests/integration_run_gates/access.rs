//! A fleet asks for access from inside a run, a person answers once, and the
//! answer reaches the fleet's next run.
//!
//! Each case issues a real run through the gate chain, asks with that run's
//! identity, and reads the policy the fleet's next run is delivered.

use super::seed::{seed_provider_resolution, workspace_of};
use super::*;

use std::borrow::Cow;

use af_crypto::entropy::Entropy;
use af_wire::access_verb::AccessRequest;
use afd_approval::{Decision, Inbox, KIND_INTEGRATION_GRANT, Requested, Resolution};
use afd_db::test_util::PlatformDefault;
use afd_fleet::run::{Committed, Terminal, Verdict};
use afd_turns::{Producer, Turns};
use serde_json::{Value, json};

/// The secret the cases ask for, and the host its body names.
pub(super) const SENTRY: &str = "sentry";
const SENTRY_HOST: &str = "sentry.io";

/// Who answers the cards.
const REVIEWER: &str = "fixture:person";

/// What a run that asked for access says as it ends.
const ASKED: &str = "I asked for access to Sentry.";

/// The person's instructions that still apply after the card is answered.
pub(super) const REQUEST: &str = "Request access to Sentry. Reply HELD 52 if approved or SKIPPED 52 if denied. Send nothing to Sentry.";

/// A fleet with one issued run, and what that run was delivered.
pub(super) struct Live {
    pub(super) ready: Ready,
    pub(super) workspace: Uuid7,
    pub(super) payload: Value,
    _default: PlatformDefault,
}

impl Live {
    pub(super) async fn issue(fixtures: &Fixtures) -> Self {
        Self::with_request(fixtures, REQUEST_JSON).await
    }

    pub(super) async fn with_request(fixtures: &Fixtures, request: &str) -> Self {
        let ready = ready_with_request(fixtures, request).await;
        let default = seed_provider_resolution(fixtures, &ready.fleet).await;
        let workspace = workspace_of(fixtures, &ready.fleet).await;
        let payload = delivered(fixtures, &ready).await;
        Self {
            ready,
            workspace,
            payload,
            _default: default,
        }
    }

    /// The issued run's id.
    pub(super) fn run_id(&self) -> Uuid7 {
        let run = self.payload.get("run_id").and_then(Value::as_str);
        Uuid7::parse(run.expect("the run's id")).expect("an issued run id")
    }

    /// The issued run's fencing token.
    pub(super) fn fencing_token(&self) -> u64 {
        self.payload
            .get("fencing_token")
            .and_then(Value::as_u64)
            .expect("an issued fencing token")
    }

    /// The run's request for `name`, at `scope`.
    pub(super) async fn ask(
        &self,
        fixtures: &Fixtures,
        name: &str,
        scope: Option<Value>,
    ) -> afd_fleet::Result<Requested> {
        let fence = self.payload.get("fencing_token").and_then(Value::as_u64);
        let request = AccessRequest {
            fencing_token: fence.expect("the run's fence"),
            call_number: None,
            name: Some(Cow::Owned(name.to_owned())),
            host: None,
            evidence: None,
            scope: scope.and_then(|scope| scope.as_object().cloned()),
        };
        let valid = garde::Unvalidated::new(request)
            .validate()
            .expect("a request inside its bounds");
        fixtures
            .plane()
            .request_access(
                &self.ready.runner,
                self.run_id(),
                &valid,
                fixtures.enrolled_at(),
            )
            .await
            .map(|asked| asked.requested)
    }

    /// Reports the issued run as ending `Waiting`, through the report path a
    /// run that asked the person takes.
    pub(super) async fn report_waiting(&self, fixtures: &Fixtures) -> Committed {
        let run = self.run_id();
        let runs = fixtures.runs();
        let reported = runs
            .load_for_report(&run, &self.ready.runner)
            .await
            .expect("the run loads")
            .expect("the run is the runner's");
        let pricing = fixtures.pricing(&run).await;
        let now = fixtures.metered_since(&self.ready.fleet).await;
        let priced = (&run, &pricing);
        let mut waiting =
            crate::report_commit::report(&run, &self.ready.runner, &reported, priced, ASKED, now);
        waiting.outcome = Terminal {
            verdict: Verdict::Waiting,
            ..waiting.outcome
        };
        runs.commit_report(waiting)
            .await
            .expect("the report reaches the datastore")
    }

    /// Ends the issued run as a report that waits would, and delivers the
    /// fleet's next head.
    pub(super) async fn next(&self, fixtures: &Fixtures) -> Option<Value> {
        settle_and_lapse(fixtures, &self.ready).await;
        let acquired =
            crate::seed::select_fleet(&fixtures.runs(), &self.ready.runner, &self.ready.fleet)
                .await?;
        drive(fixtures, &self.ready, acquired).await
    }
}

/// Assigns and delivers `ready`'s head, which must issue.
async fn delivered(fixtures: &Fixtures, ready: &Ready) -> Value {
    let assigned = assign(fixtures, ready).await;
    drive(fixtures, ready, assigned)
        .await
        .expect("the fixture fleet is delivered a run")
}

/// Settles the fleet's open turns and frees its thread.
async fn settle_and_lapse(fixtures: &Fixtures, ready: &Ready) {
    let mut connection = fixtures.database.acquire().await.expect("a connection");
    for statement in [
        "WITH moved AS (DELETE FROM exec.inbox WHERE id = $1 RETURNING *) \
         INSERT INTO exec.messages \
           (id, sequence, lane_id, fleet_id, workspace_id, kind, actor, status, \
            producer, producer_key, payload_digest, request_json, reply_provider, reply_address, \
            resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at, \
            settled_at, durable_task_id, durable_task_generation, durable_task_activity, \
            durable_task_activity_sequence, opening_counted, created_at) \
         SELECT id, sequence, lane_id, fleet_id, workspace_id, kind, actor, status, \
                producer, producer_key, payload_digest, request_json, reply_provider, \
                reply_address, resumes_turn_id, run_fence, input_run_id, input_fence, \
                opened_at, interpreted_at, clock_timestamp(), durable_task_id, \
                durable_task_generation, durable_task_activity, durable_task_activity_sequence, \
                (opened_at IS NOT NULL), created_at FROM moved",
        "UPDATE exec.attempts SET status = 'expired' WHERE turn_id = $1 AND status = 'active'",
    ] {
        sqlx::query(statement)
            .bind(&ready.turn_id)
            .execute(&mut *connection)
            .await
            .expect("the first run ends");
    }
    sqlx::query(
        "UPDATE exec.lanes \
         SET run_expires_at = clock_timestamp() - interval '1 second', \
             active_attempt_id = NULL, active_conn_id = NULL, status = 'idle', \
             ready_at = (SELECT MIN(created_at) FROM exec.inbox WHERE lane_id = exec.lanes.id) \
         WHERE fleet_id = $1",
    )
    .bind(&ready.fleet)
    .execute(&mut *connection)
    .await
    .expect("the thread is free");
}

/// `fleet`'s grants and the cards raised for them.
pub(super) async fn rows(fixtures: &Fixtures, fleet: &Uuid7) -> (i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM connector.integration_grants WHERE fleet_id = $1), \
         (SELECT count(*) FROM fleet.approval_gates WHERE fleet_id = $1 AND gate_type = $2)",
    )
    .bind(fleet)
    .bind(KIND_INTEGRATION_GRANT)
    .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("grant and card counts")
}

/// A person's answer to the card `gate`.
pub(super) async fn answer(fixtures: &Fixtures, fleet: &Uuid7, gate: &Uuid7, decision: Decision) {
    let action: String =
        sqlx::query_scalar("SELECT action_id::text FROM fleet.approval_gates WHERE id = $1")
            .bind(gate)
            .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
            .await
            .expect("the raised card");
    let turns = Turns::new(
        fixtures.database.clone(),
        fixtures.bus().clone(),
        Entropy::new(),
    );
    let resolved = Inbox::new(fixtures.database.clone(), fixtures.bus().clone(), turns)
        .resolve(&action, decision, REVIEWER, "", Some(fleet.as_str()))
        .await
        .expect("the answer is recorded");
    assert!(matches!(resolved, Resolution::Resolved(_)), "{resolved:?}");
}

/// The grant's stored `(grant_type, status)`.
async fn grant(fixtures: &Fixtures, fleet: &Uuid7, name: &str) -> (String, String) {
    sqlx::query_as("SELECT grant_type, status FROM connector.integration_grants WHERE fleet_id = $1 AND service = $2")
        .bind(fleet)
        .bind(name)
        .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
        .await
        .expect("the fleet's grant")
}

/// Whether a delivered policy holds `name` in its secrets, and whether its
/// host bypassed `network_policy.allow` (must always be `false` under 3-posture egress).
pub(super) fn holds_sentry(payload: &Value) -> (bool, bool) {
    let secrets = payload.pointer("/policy/secrets_map");
    let held = secrets.and_then(|map| map.get(SENTRY)).is_some();
    let allowed = payload
        .pointer("/policy/network_policy/allow")
        .and_then(Value::as_array)
        .is_some_and(|allow| allow.iter().any(|host| host == SENTRY_HOST));
    (held, allowed)
}

/// Raises the Sentry card from a live run, and answers the card's id.
pub(super) async fn raised(fixtures: &Fixtures, live: &Live) -> Uuid7 {
    let body = json!({"host": SENTRY_HOST, "token": "sentry-fixture-token"});
    fixtures.store_secret(&live.workspace, SENTRY, &body).await;
    match live
        .ask(fixtures, SENTRY, None)
        .await
        .expect("the request is recorded")
    {
        Requested::Raised { gate, .. } => Some(gate),
        Requested::Pending { .. } | Requested::Covered { .. } => None,
    }
    .expect("a first request raises a card")
}

// Value: protects=a run's request raises one card carrying its turn and leaves
// the grant pending as a secret, asking again raises no second card, and the
// run's `Waiting` report settles the turn waiting on that card alone;
// fails_when=a repeat raises another card, the card names no turn, or the
// report raises a question beside the card; seam=`RunService::request_access`
// and `Runs::commit_report` from an issued run over live Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_request_access_raises_one_card_and_waits() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    let gate = raised(&fixtures, &live).await;

    let again = live
        .ask(&fixtures, SENTRY, None)
        .await
        .expect("a repeat is answered");

    assert!(matches!(again, Requested::Pending { .. }), "{again:?}");
    assert_eq!(rows(&fixtures, &live.ready.fleet).await, (1, 1));
    assert_eq!(
        grant(&fixtures, &live.ready.fleet, SENTRY).await,
        ("secret".to_owned(), "pending".to_owned())
    );
    let turn: Option<Uuid7> =
        sqlx::query_scalar("SELECT turn_id FROM fleet.approval_gates WHERE id = $1")
            .bind(&gate)
            .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
            .await
            .expect("the card");
    assert_eq!(
        turn,
        Some(live.ready.turn_id.clone()),
        "the card carries the asking turn"
    );

    let settled = live.report_waiting(&fixtures).await;
    assert!(matches!(settled, Committed::Settled { .. }), "{settled:?}");
    let (status, questions): (String, i64) = sqlx::query_as(
        "SELECT status, (SELECT count(*) FROM fleet.approval_gates \
           WHERE turn_id = $1 AND gate_type = $2) FROM exec.messages WHERE id = $1",
    )
    .bind(&live.ready.turn_id)
    .bind(afd_api_wire::approval::GATE_TYPE_QUESTION)
    .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("the asking turn");
    assert_eq!(
        (status.as_str(), questions),
        (af_core::turn::status::WAITING, 0),
        "the turn waits on the card, with no question beside it"
    );
    assert_eq!(rows(&fixtures, &live.ready.fleet).await, (1, 1));
    fixtures.cleanup().await;
}

/// The runner sees the person's request and its decision as distinct messages, even without a checkpoint.
pub(super) fn assert_credential_continuation(live: &Live, delivered: &Value, decision: &str) {
    let bytes = serde_json::to_vec(delivered).expect("the delivered assignment encodes");
    let resumed: af_wire::run::RunPayload<'_> =
        serde_json::from_slice(&bytes).expect("runner assignment");
    assert_eq!(resumed.turn_resume, None);
    let [asking]: &[_; 1] = resumed
        .history
        .as_slice()
        .try_into()
        .expect("a credential decision carries exactly its asking turn");
    assert_eq!(asking.message, REQUEST);
    assert_eq!(asking.actor, ACTOR);
    assert_eq!(asking.event_type, Some(af_wire::turn::TurnKind::Chat));
    assert_eq!(
        asking.calls,
        Vec::new(),
        "no tool call was available to replay"
    );
    let answer = resumed
        .event
        .question_answer()
        .expect("the card's decision");
    assert_eq!(answer.asked_turn_id, live.ready.turn_id.as_str());
    assert_eq!(answer.message, decision);
}

// Value: protects=Approve hands the fleet's next run the secret and its host,
// and no other workspace secret; fails_when=the policy declares every vault
// entry, or the approval writes no answer turn; seam=the card's resolve and a
// second delivery over live Postgres and NATS.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_approved_request_resumes_the_turn_with_the_secret() {
    let fixtures = Fixtures::create().await;
    let live = Live::with_request(&fixtures, &json!({"message": REQUEST}).to_string()).await;
    assert_eq!(
        holds_sentry(&live.payload),
        (false, false),
        "nothing is held before"
    );
    let gate = raised(&fixtures, &live).await;

    answer(&fixtures, &live.ready.fleet, &gate, Decision::Approved).await;
    let answers: i64 =
        sqlx::query_scalar("SELECT count(*) FROM exec.inbox WHERE fleet_id = $1 AND producer = $2")
            .bind(&live.ready.fleet)
            .bind(Producer::QuestionAnswer.as_str())
            .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
            .await
            .expect("answer turns");
    let resumed = live
        .next(&fixtures)
        .await
        .expect("the answer turn is delivered");

    assert_eq!(
        grant(&fixtures, &live.ready.fleet, SENTRY).await.1,
        "approved"
    );
    assert_eq!(answers, 1, "one answer turn resumes the fleet");
    assert_credential_continuation(&live, &resumed, "approved");
    assert_eq!(holds_sentry(&resumed), (true, false));
    let declared = resumed
        .pointer("/policy/secrets_map")
        .and_then(Value::as_object)
        .map_or(0, serde_json::Map::len);
    assert_eq!(declared, 1, "no other workspace secret is declared");
    fixtures.cleanup().await;
}

// Value: protects=Deny leaves the grant revoked and the next run without the
// secret; fails_when=a denied grant is read as access; seam=the card's resolve
// and a second delivery over live Postgres and NATS.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_denied_request_resumes_the_turn_without_access() {
    let fixtures = Fixtures::create().await;
    let live = Live::with_request(&fixtures, &json!({"message": REQUEST}).to_string()).await;
    let gate = raised(&fixtures, &live).await;

    answer(&fixtures, &live.ready.fleet, &gate, Decision::Denied).await;
    let resumed = live
        .next(&fixtures)
        .await
        .expect("the answer turn is delivered");

    assert_eq!(
        grant(&fixtures, &live.ready.fleet, SENTRY).await.1,
        "revoked"
    );
    assert_eq!(holds_sentry(&resumed), (false, false));
    assert_credential_continuation(&live, &resumed, "denied");
    fixtures.cleanup().await;
}
