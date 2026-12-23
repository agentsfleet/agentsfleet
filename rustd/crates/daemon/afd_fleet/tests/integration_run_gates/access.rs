//! Workspace secrets, connected apps, and MCP servers are inherited by default.
//! When a person explicitly restricts a resource on a fleet, `request_access`
//! raises one `access_restore` card, and Approve lifts the restriction and
//! resumes the run with access restored.

use super::seed::{seed_provider_resolution, workspace_of};
use super::*;

use std::borrow::Cow;

use af_crypto::entropy::Entropy;
use af_wire::access_verb::AccessRequest;
use afd_api_wire::access::namespace;
use afd_api_wire::approval::GATE_TYPE_ACCESS_RESTORE;
use afd_approval::{Decision, Inbox, Requested, Resolution};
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
const ASKED: &str = "I asked to restore access to Sentry.";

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

    /// The run's request to restore `name`.
    pub(super) async fn ask(
        &self,
        fixtures: &Fixtures,
        name: &str,
    ) -> afd_fleet::Result<Requested> {
        let fence = self.payload.get("fencing_token").and_then(Value::as_u64);
        let request = AccessRequest {
            fencing_token: fence.expect("the run's fence"),
            call_number: None,
            name: Cow::Owned(name.to_owned()),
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

/// Reports `Waiting` with an optional tool trace.
pub(super) async fn report_silent_waiting_with_trace(
    fixtures: &Fixtures,
    live: &Live,
    tool_calls: Option<&str>,
) -> Committed {
    let run = live.run_id();
    let runs = fixtures.runs();
    let reported = runs
        .load_for_report(&run, &live.ready.runner)
        .await
        .expect("the run loads")
        .expect("the run is the runner's");
    let pricing = fixtures.pricing(&run).await;
    let now = fixtures.metered_since(&live.ready.fleet).await;
    let priced = (&run, &pricing);
    let mut waiting =
        crate::report_commit::report(&run, &live.ready.runner, &reported, priced, "", now);
    waiting.outcome = Terminal {
        verdict: Verdict::Waiting,
        tool_calls,
        ..waiting.outcome
    };
    runs.commit_report(waiting)
        .await
        .expect("the silent waiting report commits")
}

/// Commits an explicit `Waiting` or `Succeeded` report for a delivered run.
pub(super) async fn report_delivered(
    fixtures: &Fixtures,
    ready: &Ready,
    run_id: &Uuid7,
    verdict: Verdict<'_>,
) {
    let runs = fixtures.runs();
    let reported = runs
        .load_for_report(run_id, &ready.runner)
        .await
        .expect("the run loads")
        .expect("the run is the runner's");
    let pricing = fixtures.pricing(run_id).await;
    let now = fixtures.metered_since(&ready.fleet).await;
    let priced = (run_id, &pricing);
    let mut report =
        crate::report_commit::report(run_id, &ready.runner, &reported, priced, "", now);
    report.outcome = Terminal {
        verdict,
        ..report.outcome
    };
    let committed = runs.commit_report(report).await.expect("report commits");
    assert!(
        matches!(committed, Committed::Settled { .. }),
        "{committed:?}"
    );
}

/// Assigns and delivers the fleet's next head.
pub(super) async fn deliver_next(
    fixtures: &Fixtures,
    ready: &Ready,
    selectable: &str,
    delivered: &str,
) -> (Uuid7, Value) {
    let acquired = crate::seed::select_fleet(&fixtures.runs(), &ready.runner, &ready.fleet)
        .await
        .expect(selectable);
    let turn = acquired.turn_id.clone();
    let run = Box::pin(drive(fixtures, ready, acquired))
        .await
        .expect(delivered);
    (turn, run)
}

/// Extracts `(run_id, fencing_token)` from a delivered `RunPayload` JSON value.
pub(super) fn run_identity(run: &Value) -> (Uuid7, u64) {
    let run_id = Uuid7::parse(
        run.get("run_id")
            .and_then(Value::as_str)
            .expect("delivered run_id"),
    )
    .expect("valid run uuid");
    let fence = run
        .get("fencing_token")
        .and_then(Value::as_u64)
        .expect("delivered fencing_token");
    (run_id, fence)
}

/// Assigns and delivers `ready`'s head, which must issue.
pub(super) async fn delivered(fixtures: &Fixtures, ready: &Ready) -> Value {
    let assigned = assign(fixtures, ready).await;
    drive(fixtures, ready, assigned)
        .await
        .expect("the fixture fleet is delivered a run")
}

/// Settles the fleet's open turns and frees its thread.
async fn settle_and_lapse(fixtures: &Fixtures, ready: &Ready) {
    let mut connection = fixtures.database.acquire().await.expect("a connection");
    for statement in [
        "WITH moved AS (DELETE FROM loops.active_turns WHERE id = $1 RETURNING *) \
         INSERT INTO loops.done_turns \
           (id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status, \
            producer, producer_key, payload_digest, request_json, reply_provider, reply_address, \
            resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at, \
            settled_at, durable_task_id, durable_task_generation, durable_task_activity, \
            durable_task_activity_sequence, opening_counted, created_at) \
         SELECT id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status, \
                producer, producer_key, payload_digest, request_json, reply_provider, \
                reply_address, resumes_turn_id, run_fence, input_run_id, input_fence, \
                opened_at, interpreted_at, clock_timestamp(), durable_task_id, \
                durable_task_generation, durable_task_activity, durable_task_activity_sequence, \
                (opened_at IS NOT NULL), created_at FROM moved",
        "UPDATE loops.runs SET status = 'expired' WHERE turn_id = $1 AND status = 'active'",
    ] {
        sqlx::query(statement)
            .bind(&ready.turn_id)
            .execute(&mut *connection)
            .await
            .expect("the first run ends");
    }
    sqlx::query(
        "UPDATE loops.threads \
         SET run_expires_at = clock_timestamp() - interval '1 second', \
             active_run_id = NULL, active_connection_id = NULL, status = 'idle', \
             ready_at = (SELECT MIN(created_at) FROM loops.active_turns WHERE thread_id = loops.threads.id) \
         WHERE fleet_id = $1",
    )
    .bind(&ready.fleet)
    .execute(&mut *connection)
    .await
    .expect("the thread is free");
}

/// `fleet`'s active restrictions and restore approval cards.
pub(super) async fn rows(fixtures: &Fixtures, fleet: &Uuid7) -> (i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM fleet.access_restrictions WHERE fleet_id = $1), \
         (SELECT count(*) FROM fleet.approvals WHERE fleet_id = $1 AND approval_type = $2)",
    )
    .bind(fleet)
    .bind(GATE_TYPE_ACCESS_RESTORE)
    .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("restriction and card counts")
}

/// Whether `fleet` still has an active vault restriction on `name`.
async fn is_restricted(fixtures: &Fixtures, fleet: &Uuid7, name: &str) -> bool {
    sqlx::query_scalar(
        "SELECT EXISTS( \
             SELECT 1 FROM fleet.access_restrictions \
             WHERE fleet_id = $1 AND resource_namespace = $2 AND resource_name = $3 \
         )",
    )
    .bind(fleet)
    .bind(namespace::VAULT)
    .bind(name)
    .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("the fleet's restriction check")
}

/// A person's answer to the card `gate`.
pub(super) async fn answer(fixtures: &Fixtures, fleet: &Uuid7, gate: &Uuid7, decision: Decision) {
    let action: String =
        sqlx::query_scalar("SELECT action_id::text FROM fleet.approvals WHERE id = $1")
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

/// Whether a delivered policy holds `sentry` in its secrets, and whether an
/// unexpected `network_policy.allow` field is present (must always be `false`).
pub(super) fn holds_sentry(payload: &Value) -> (bool, bool) {
    let secrets = payload.pointer("/policy/secrets_map");
    let held = secrets.and_then(|map| map.get(SENTRY)).is_some();
    let allowed = payload.pointer("/policy/network_policy/allow").is_some();
    (held, allowed)
}

/// Stores `sentry`, restricts it on `live`'s fleet, and raises its restore card.
pub(super) async fn raised(fixtures: &Fixtures, live: &Live) -> Uuid7 {
    let body = json!({"host": SENTRY_HOST, "token": "sentry-fixture-token"});
    fixtures.store_secret(&live.workspace, SENTRY, &body).await;
    fixtures.restrict_vault(&live.ready.fleet, SENTRY).await;
    match live
        .ask(fixtures, SENTRY)
        .await
        .expect("the request is recorded")
    {
        Requested::Raised { gate, .. } => Some(gate),
        Requested::Pending { .. } | Requested::Covered => None,
    }
    .expect("a restricted resource raises a restore card")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_request_access_raises_one_card_and_waits() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    let gate = raised(&fixtures, &live).await;

    let again = live
        .ask(&fixtures, SENTRY)
        .await
        .expect("a repeat is answered");

    assert!(matches!(again, Requested::Pending { .. }), "{again:?}");
    assert_eq!(rows(&fixtures, &live.ready.fleet).await, (1, 1));
    assert!(is_restricted(&fixtures, &live.ready.fleet, SENTRY).await);
    let turn: Option<Uuid7> =
        sqlx::query_scalar("SELECT turn_id FROM fleet.approvals WHERE id = $1")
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
        "SELECT status, (SELECT count(*) FROM fleet.approvals \
           WHERE turn_id = $1 AND approval_type = $2) FROM loops.done_turns WHERE id = $1",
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_approved_restore_resumes_the_turn_with_the_secret() {
    let fixtures = Fixtures::create().await;
    let live = Live::with_request(&fixtures, &json!({"message": REQUEST}).to_string()).await;
    assert_eq!(
        holds_sentry(&live.payload),
        (false, false),
        "nothing is held before"
    );
    let gate = raised(&fixtures, &live).await;

    answer(&fixtures, &live.ready.fleet, &gate, Decision::Approved).await;
    let answers: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM loops.active_turns WHERE fleet_id = $1 AND producer = $2",
    )
    .bind(&live.ready.fleet)
    .bind(Producer::QuestionAnswer.as_str())
    .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("answer turns");
    let resumed = live
        .next(&fixtures)
        .await
        .expect("the answer turn is delivered");

    assert!(
        !is_restricted(&fixtures, &live.ready.fleet, SENTRY).await,
        "approving the restore card lifts the restriction"
    );
    assert_eq!(answers, 1, "one answer turn resumes the fleet");
    assert_credential_continuation(&live, &resumed, "approved");
    assert_eq!(holds_sentry(&resumed), (true, false));
    fixtures.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_denied_restore_resumes_the_turn_without_access() {
    let fixtures = Fixtures::create().await;
    let live = Live::with_request(&fixtures, &json!({"message": REQUEST}).to_string()).await;
    let gate = raised(&fixtures, &live).await;

    answer(&fixtures, &live.ready.fleet, &gate, Decision::Denied).await;
    let resumed = live
        .next(&fixtures)
        .await
        .expect("the answer turn is delivered");

    assert!(
        is_restricted(&fixtures, &live.ready.fleet, SENTRY).await,
        "denying leaves the restriction in place"
    );
    assert_eq!(holds_sentry(&resumed), (false, false));
    assert_credential_continuation(&live, &resumed, "denied");
    fixtures.cleanup().await;
}
