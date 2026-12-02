//! Connected integration consent: a workspace's GitHub connection approves its
//! fleet's `request_access` automatically, raises no fallback question card on
//! `Waiting`, resumes the turn with the new binding, allows `task_start` to
//! bind against the resumed asking turn, and widens across repositories with
//! differing bases without narrowing. Secrets, revoked grants, and turns
//! started by another fleet still wait on a person.

use std::borrow::Cow;

use af_core::etag::sha256_hex;
use af_crypto::entropy::Entropy;
use af_wire::access_verb::AccessRequest;
use af_wire::decision::NoulCriteria;
use af_wire::durable_task::{
    DurableTaskBindingItem, DurableTaskBindingsInput, DurableTaskRequestedTarget,
    DurableTaskStatement,
};
use afd_approval::{Decision, Requested};
use afd_fleet::durable_task::{
    DurableTaskDependencies, DurableTaskLifecycle as _, DurableTaskRun, DurableTasks,
};
use afd_fleet::run::access::AccessAsked;
use afd_fleet::run::{Committed, Terminal, Verdict};
use afd_turns::Turns;
use serde_json::{Value, json};

use super::access::{Live, SENTRY, answer, rows};
use super::*;
use crate::grants::GITHUB;

const PRIYA_MESSAGE: &str = "fix PR #11 in linkwarden";

/// Sends `request_access` for `name` through `plane_with_approvals`, which
/// wires `afd_approval::Inbox` onto `Runs` as production `agentsfleetd` does.
async fn ask_connected(
    fixtures: &Fixtures,
    runner: &Uuid7,
    run_id: Uuid7,
    fence: u64,
    name: &str,
    scope: Option<Value>,
) -> AccessAsked {
    let request = AccessRequest {
        fencing_token: fence,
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

/// Reports `run_id` as `Waiting` with an empty response text (the silent wait
/// a connection-approved request uses so no outbound message is sent).
async fn report_silent_waiting(fixtures: &Fixtures, live: &Live) -> Committed {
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
        ..waiting.outcome
    };
    runs.commit_report(waiting)
        .await
        .expect("the silent waiting report commits")
}

/// Enables the durable-task capability flag on `runner` so `guard::run` accepts
/// `task_start` from it.
async fn enable_durable_tasks(fixtures: &Fixtures, runner: &Uuid7) {
    sqlx::query("UPDATE runner.runners SET capability_report = $2::jsonb WHERE id = $1")
        .bind(runner)
        .bind(json!({ af_wire::durable_task::CAPABILITY: true }).to_string())
        .execute(&mut *fixtures.database.acquire().await.expect("a connection"))
        .await
        .expect("runner durable task capability is set");
}

/// Calls `DurableTasks::interpret` (`task_start`) from `run_id` targeting
/// `source_turn`, proving a resumed `QuestionAnswer` run binds the asking turn.
async fn bind_task_from_resumed_run(
    fixtures: &Fixtures,
    runner: &Uuid7,
    run_id: &Uuid7,
    fence: u64,
    source_turn: &Uuid7,
) {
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
    let valid_bind = garde::Unvalidated::new(input)
        .validate()
        .expect("valid binding input");
    let plane = fixtures.plane_with_approvals();
    let turns = Turns::new(
        fixtures.database.clone(),
        fixtures.bus().clone(),
        Entropy::new(),
    );
    let tasks = DurableTasks::new(
        plane.runs.clone(),
        turns,
        DurableTaskDependencies::from(&plane),
    );
    let bound = tasks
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
    assert!(
        bound
            .items
            .first()
            .and_then(|item| item.durable_task_id.as_ref())
            .is_some()
    );
}

// Value: protects=Priya's end-to-end flow: plain request_access(github, write, no base)
// auto-approves via the workspace's GitHub connection, Waiting raises zero fallback
// question cards (B1), Run 2 resumes with the write binding, task_start binds against
// Turn 1 across the QuestionAnswer chain (B3), and widening across repos with differing
// bases preserves each repo's own base; fails_when=connection approval is skipped, a
// phantom question card is inserted, task_start refuses the resumed waiting turn, or
// widening drops an earlier repository's base; seam=RunService::request_access +
// Runs::commit_report + delivery + DurableTasks::interpret over live Postgres and NATS.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_connected_github_request_approves_resumes_binds_task_and_widens() {
    let fixtures = Fixtures::create().await;
    let live = Live::with_request(&fixtures, &json!({"message": PRIYA_MESSAGE}).to_string()).await;
    sqlx::query("UPDATE thread.turns SET actor = 'steer:user_priya' WHERE id = $1")
        .bind(&live.ready.turn_id)
        .execute(&mut *fixtures.database.acquire().await.expect("a connection"))
        .await
        .expect("Turn 1 actor set to Priya");
    fixtures.connect_github(&live.workspace).await;
    enable_durable_tasks(&fixtures, &live.ready.runner).await;

    let fence = live
        .payload
        .get("fencing_token")
        .and_then(Value::as_u64)
        .expect("run 1 fence");
    let first = ask_connected(
        &fixtures,
        &live.ready.runner,
        live.run_id(),
        fence,
        GITHUB,
        Some(json!({"repositories": ["agentsfleet/linkwarden"], "access": "write"})),
    )
    .await;
    assert!(
        matches!(
            first.requested,
            Requested::Raised {
                reopened_revoked: false,
                ..
            }
        ),
        "{first:?}"
    );
    assert!(first.approved_by_connection);

    let settled = report_silent_waiting(&fixtures, &live).await;
    assert!(matches!(settled, Committed::Settled { .. }), "{settled:?}");
    let question_cards: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM fleet.approval_gates WHERE turn_id = $1 AND gate_type = $2",
    )
    .bind(&live.ready.turn_id)
    .bind(afd_api_wire::approval::GATE_TYPE_QUESTION)
    .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("question card count");
    assert_eq!(question_cards, 0, "no phantom question card on Waiting");

    let acquired =
        crate::seed::select_fleet(&fixtures.runs(), &live.ready.runner, &live.ready.fleet)
            .await
            .expect("the admitted answer turn is selectable");
    let run2 = drive(&fixtures, &live.ready, acquired)
        .await
        .expect("Run 2 is delivered");
    let binding = run2
        .pointer("/policy/repository_binding")
        .expect("Run 2 holds the approved repository_binding");
    assert_eq!(binding["repositories"], json!(["agentsfleet/linkwarden"]));
    assert_eq!(binding["access"], json!("write"));

    let run2_id = Uuid7::parse(
        run2.get("run_id")
            .and_then(Value::as_str)
            .expect("run 2 id"),
    )
    .expect("run 2 uuid");
    let run2_fence = run2
        .get("fencing_token")
        .and_then(Value::as_u64)
        .expect("run 2 fence");
    bind_task_from_resumed_run(
        &fixtures,
        &live.ready.runner,
        &run2_id,
        run2_fence,
        &live.ready.turn_id,
    )
    .await;

    assert_widened_scope(
        &fixtures,
        &live.ready.fleet,
        &live.ready.runner,
        run2_id,
        run2_fence,
    )
    .await;

    fixtures.cleanup().await;
}

/// Widens the approved GitHub grant to a second repository with its own base
/// and verifies the stored scope keeps the earlier repository unpinned.
async fn assert_widened_scope(
    fixtures: &Fixtures,
    fleet: &Uuid7,
    runner: &Uuid7,
    run_id: Uuid7,
    fence: u64,
) {
    let widened = ask_connected(
        fixtures,
        runner,
        run_id,
        fence,
        GITHUB,
        Some(json!({
            "repositories": ["agentsfleet/docs"],
            "access": "write",
            "base": "main",
        })),
    )
    .await;
    assert!(widened.approved_by_connection);
    let stored_scope: Value = sqlx::query_scalar(
        "SELECT scope FROM connector.integration_grants WHERE fleet_id = $1 AND service = $2",
    )
    .bind(fleet)
    .bind(GITHUB)
    .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("widened grant scope");
    assert_eq!(
        stored_scope,
        json!({
            "repositories": ["agentsfleet/linkwarden", "agentsfleet/docs"],
            "access": "write",
            "bases": {"agentsfleet/docs": "main"},
        })
    );
}

// Value: protects=connection auto-approval never bypasses a person's gate for
// secrets or a previously revoked grant; fails_when=either resolves without a
// person; seam=RunService::request_access with afd_approval::Inbox wired.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn secrets_and_revoked_grants_still_wait_on_a_person() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    fixtures.connect_github(&live.workspace).await;
    fixtures
        .store_secret(
            &live.workspace,
            SENTRY,
            &json!({"host": "sentry.io", "token": "fixture"}),
        )
        .await;
    let fence = live
        .payload
        .get("fencing_token")
        .and_then(Value::as_u64)
        .expect("fence");

    let secret = ask_connected(
        &fixtures,
        &live.ready.runner,
        live.run_id(),
        fence,
        SENTRY,
        None,
    )
    .await;
    assert!(!secret.approved_by_connection);
    assert!(matches!(secret.requested, Requested::Raised { .. }));

    let scope = json!({"repositories": ["agentsfleet/linkwarden"], "access": "read"});
    let first = ask_connected(
        &fixtures,
        &live.ready.runner,
        live.run_id(),
        fence,
        GITHUB,
        Some(scope.clone()),
    )
    .await;
    assert!(first.approved_by_connection);
    sqlx::query(
        "UPDATE connector.integration_grants \
            SET status = $3, approved_at = NULL, revoked_at = now() \
          WHERE fleet_id = $1 AND service = $2",
    )
    .bind(&live.ready.fleet)
    .bind(GITHUB)
    .bind(afd_api_wire::grant::status::REVOKED)
    .execute(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("grant revoked by person");

    let reopened = ask_connected(
        &fixtures,
        &live.ready.runner,
        live.run_id(),
        fence,
        GITHUB,
        Some(scope),
    )
    .await;
    assert!(
        matches!(
            reopened.requested,
            Requested::Raised {
                reopened_revoked: true,
                ..
            }
        ),
        "{reopened:?}"
    );
    assert!(!reopened.approved_by_connection);
    let Requested::Raised { gate, .. } = reopened.requested else {
        unreachable!("checked above");
    };
    answer(&fixtures, &live.ready.fleet, &gate, Decision::Denied).await;

    fixtures.cleanup().await;
}

// Value: protects=a turn started by another fleet cannot widen GitHub access
// automatically; fails_when=a fleet-actor turn auto-approves; seam=request_access
// with afd_approval::Inbox wired over live Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fleet_actor_turn_still_waits_on_a_person() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    fixtures.connect_github(&live.workspace).await;
    sqlx::query("UPDATE thread.turns SET actor = $2 WHERE id = $1")
        .bind(&live.ready.turn_id)
        .bind(format!("fleet:{}", live.ready.fleet))
        .execute(&mut *fixtures.database.acquire().await.expect("a connection"))
        .await
        .expect("turn actor set to another fleet");
    let fence = live
        .payload
        .get("fencing_token")
        .and_then(Value::as_u64)
        .expect("fence");
    let fleet_turn = ask_connected(
        &fixtures,
        &live.ready.runner,
        live.run_id(),
        fence,
        GITHUB,
        Some(json!({"repositories": ["agentsfleet/docs"], "access": "write"})),
    )
    .await;
    assert!(!fleet_turn.approved_by_connection);
    assert_eq!(rows(&fixtures, &live.ready.fleet).await, (1, 1));

    fixtures.cleanup().await;
}
