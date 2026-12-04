//! Connected integration consent: a workspace's GitHub connection approves its
//! fleet's `request_access` automatically, raises no fallback question card on
//! `Waiting`, resumes the turn with the new binding, allows `task_start` to
//! bind against the resumed asking turn, and widens across repositories with
//! differing bases without narrowing. Secrets, revoked grants, and turns
//! started by another fleet still wait on a person.
//!
//! This module holds the steps the consent cases share. The cases sit beside
//! it, one file per flow: `access_consent_resume` approves, resumes, widens
//! and chains; `access_consent_person` holds what still waits on a person;
//! `access_consent_mint` holds the token a write grant mints;
//! `access_consent_revocation` sets a person's revocation against consent;
//! `access_consent_answers` sets a person's answer against consent;
//! `access_consent_retry` retries a request on the same turn;
//! `access_consent_decision` reserves a goal check from the resumed run.

use std::borrow::Cow;

use af_core::etag::sha256_hex;
use af_crypto::entropy::Entropy;
use af_wire::access_verb::AccessRequest;
use af_wire::decision::NoulCriteria;
use af_wire::durable_task::{
    DurableTaskBindingItem, DurableTaskBindingsInput, DurableTaskRequestedTarget,
    DurableTaskStatement,
};
use afd_approval::{GrantKind, Inbox, IntegrationGrants, Requested, Wanted};
use afd_fleet::durable_task::{
    DurableTaskDependencies, DurableTaskLifecycle as _, DurableTaskRun, DurableTasks,
};
use afd_fleet::run::access::AccessAsked;
use afd_fleet::run::{Committed, Terminal, Verdict};
use afd_turns::Turns;
use serde_json::{Value, json};

use super::access::Live;
use super::*;
use crate::grants::GITHUB;

/// What Priya asks the fleet to do in Turn 1.
pub(super) const PRIYA_MESSAGE: &str = "fix PR #11 in linkwarden";

/// Who connection consent records as answering a card.
pub(super) const CONNECTION: &str = "connection:github";

/// Run 1 of Priya's request, on a fleet whose workspace connected GitHub.
pub(super) async fn connected_priya(fixtures: &Fixtures) -> Live {
    let live = Live::with_request(fixtures, &json!({"message": PRIYA_MESSAGE}).to_string()).await;
    fixtures.connect_github(&live.workspace).await;
    live
}

/// Run 1 of Priya's request with Turn 1 sent by Priya, GitHub connected, and
/// a runner that accepts `task_start`.
pub(super) async fn priya_with_tasks(fixtures: &Fixtures) -> Live {
    let live = Live::with_request(fixtures, &json!({"message": PRIYA_MESSAGE}).to_string()).await;
    sqlx::query("UPDATE thread.turns SET actor = 'steer:user_priya' WHERE id = $1")
        .bind(&live.ready.turn_id)
        .execute(&mut *fixtures.database.acquire().await.expect("a connection"))
        .await
        .expect("Turn 1 actor set to Priya");
    fixtures.connect_github(&live.workspace).await;
    enable_durable_tasks(fixtures, &live.ready.runner).await;
    live
}

/// Sends `request_access` for `name` through `plane_with_approvals`, which
/// wires `afd_approval::Inbox` onto `Runs` as production `agentsfleetd` does.
pub(super) async fn ask_connected(
    fixtures: &Fixtures,
    runner: &Uuid7,
    run_id: Uuid7,
    fence: u64,
    name: &str,
    scope: Option<Value>,
) -> AccessAsked {
    let request = AccessRequest {
        fencing_token: fence,
        call_number: None,
        name: Some(Cow::Owned(name.to_owned())),
        host: None,
        evidence: None,
        scope: scope.and_then(|value| value.as_object().cloned()),
    };
    let valid = garde::Unvalidated::new(request)
        .validate()
        .expect("a request inside its bounds");
    fixtures
        .plane_with_approvals()
        .request_access(runner, run_id, &valid, fixtures.enrolled_at())
        .await
        .expect("connected access request is answered")
}

/// Asks for write access to `agentsfleet/linkwarden` from Run 1, which the
/// connection approves, and reports Run 1 as a silent `Waiting`.
pub(super) async fn approve_linkwarden_and_wait(fixtures: &Fixtures, live: &Live) {
    let (run1_id, fence1) = run_identity(&live.payload);
    let first = ask_connected(
        fixtures,
        &live.ready.runner,
        run1_id,
        fence1,
        GITHUB,
        Some(json!({"repositories": ["agentsfleet/linkwarden"], "access": "write"})),
    )
    .await;
    assert!(first.approved_by_connection);
    let _ = report_silent_waiting(fixtures, live).await;
}

/// Reports `run_id` as `Waiting` with an empty response text (the silent wait
/// a connection-approved request uses so no outbound message is sent).
pub(super) async fn report_silent_waiting(fixtures: &Fixtures, live: &Live) -> Committed {
    report_silent_waiting_after(fixtures, live, None, None).await
}

/// Reports `Waiting` after the run read through a folded message.
pub(super) async fn report_silent_waiting_after(
    fixtures: &Fixtures,
    live: &Live,
    read_through: Option<i64>,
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
    waiting.folded_through_sequence = read_through;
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

/// Assigns and delivers the fleet's next head: the turn it was assigned for,
/// and the run it was delivered.
///
/// The gate chain's future is boxed, because held inline beside the
/// assignment it pushes every caller's future past `clippy::large_futures`.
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

/// Enables the durable-task capability flag on `runner` so `guard::run` accepts
/// `task_start` from it.
async fn enable_durable_tasks(fixtures: &Fixtures, runner: &Uuid7) {
    sqlx::query(
        "UPDATE runner.runners \
            SET capability_report = COALESCE(capability_report, '{}'::jsonb) || $2::jsonb \
          WHERE id = $1",
    )
    .bind(runner)
    .bind(json!({ af_wire::durable_task::CAPABILITY: true }).to_string())
    .execute(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("runner durable task capability is set");
}

/// Calls `DurableTasks::interpret` (`task_start`) from `run_id` targeting
/// `source_turn`, proving a resumed `QuestionAnswer` run binds the asking turn.
/// Answers the task it bound.
pub(super) async fn bind_task_from_resumed_run(
    fixtures: &Fixtures,
    runner: &Uuid7,
    run_id: &Uuid7,
    fence: u64,
    source_turn: &Uuid7,
) -> Uuid7 {
    let valid_bind = priya_binding(fence, source_turn);
    let bound = durable_tasks(fixtures)
        .interpret(
            DurableTaskRun {
                runner_id: runner,
                run_id,
                fencing_token: fence,
            },
            &valid_bind,
        )
        .await
        .expect("task_start on resumed QuestionAnswer run binds Turn 1 cleanly");
    assert_eq!(bound.items.len(), 1);
    let task = bound
        .items
        .first()
        .and_then(|item| item.durable_task_id.as_deref())
        .expect("the binding owns a task");
    Uuid7::parse(task).expect("a task UUIDv7")
}

/// One new-work binding over all of Priya's message from `source_turn`, under
/// the plan digest its interpretation hashes to.
fn priya_binding(fence: u64, source_turn: &Uuid7) -> garde::Valid<DurableTaskBindingsInput> {
    let mut input = DurableTaskBindingsInput {
        fencing_token: fence,
        source_turn_id: source_turn.to_string(),
        plan_digest: "0".repeat(64),
        items: vec![DurableTaskBindingItem::NewWork {
            source_start: 0,
            source_end: i32::try_from(PRIYA_MESSAGE.len()).expect("short message"),
            title: "Fix PR #11".to_owned(),
            target: DurableTaskRequestedTarget::ApiOnly,
            statements: vec![DurableTaskStatement {
                id: "s1".to_owned(),
                question: "Are checks green?".to_owned(),
                criteria: NoulCriteria {
                    yes: "All required checks pass.".to_owned(),
                    no: "A check fails or is missing.".to_owned(),
                },
            }],
        }],
    };
    let digest = sha256_hex(&serde_json::to_vec(&input.interpretation()).expect("binding json"));
    input.plan_digest = digest;
    garde::Unvalidated::new(input)
        .validate()
        .expect("valid binding input")
}

/// The durable-task verbs over the plane `plane_with_approvals` wires.
fn durable_tasks(fixtures: &Fixtures) -> DurableTasks {
    let plane = fixtures.plane_with_approvals();
    DurableTasks::new(
        plane.runs.clone(),
        turns(fixtures),
        DurableTaskDependencies::from(&plane),
    )
}

/// The turn ledger over the fixture's Postgres and bus.
pub(super) fn turns(fixtures: &Fixtures) -> Turns {
    Turns::new(
        fixtures.database.clone(),
        fixtures.bus().clone(),
        Entropy::new(),
    )
}

/// The approval inbox over the fixture's Postgres and bus, landing answer
/// turns through `turns`.
pub(super) fn inbox(fixtures: &Fixtures, turns: Turns) -> Inbox {
    Inbox::new(fixtures.database.clone(), fixtures.bus().clone(), turns)
}

/// Raises Turn 1's GitHub card at `scope` with connection consent asked for,
/// as `request_access` does before consent resolves it.
pub(super) async fn raise_card(
    grants: &IntegrationGrants,
    fixtures: &Fixtures,
    live: &Live,
    scope: &str,
    raises: &str,
) -> Requested {
    grants
        .request(
            &live.workspace,
            &live.ready.fleet,
            Wanted {
                name: GITHUB,
                kind: GrantKind::Integration,
                scope: Some(scope),
                redirect: None,
                turn: &live.ready.turn_id,
                call: None,
                connection_consent: true,
            },
            fixtures.enrolled_at(),
        )
        .await
        .expect(raises)
}

/// `scope` as a GitHub grant records it.
pub(super) fn recorded_scope(scope: &Value) -> String {
    let binding = af_fleet_runtime::config::RepositoryBinding::parse(&scope.to_string())
        .expect("valid scope");
    serde_json::to_string(&binding.recorded()).expect("recorded scope json")
}

/// How many answer turns resume `turn`.
pub(super) async fn continuations(fixtures: &Fixtures, turn: &Uuid7) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM thread.turns WHERE resumes_turn_id = $1")
        .bind(turn)
        .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
        .await
        .expect("continuation count loads")
}
