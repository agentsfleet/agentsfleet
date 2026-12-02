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
// question cards, Run 2 resumes with the write binding, task_start binds against
// Turn 1 across the QuestionAnswer chain, and widening across repos with differing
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
// automatically, including on a resumed QuestionAnswer continuation after a
// person approves an earlier card; fails_when=either the initial fleet turn or
// its continuation auto-approves; seam=request_access with afd_approval::Inbox
// wired over live Postgres.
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
    let Requested::Raised { gate, .. } = fleet_turn.requested else {
        unreachable!("expected a pending card for the fleet-started turn");
    };
    answer(&fixtures, &live.ready.fleet, &gate, Decision::Approved).await;
    let _ = report_silent_waiting(&fixtures, &live).await;

    let acquired =
        crate::seed::select_fleet(&fixtures.runs(), &live.ready.runner, &live.ready.fleet)
            .await
            .expect("the person-approved continuation is selectable");
    let run2 = drive(&fixtures, &live.ready, acquired)
        .await
        .expect("Run 2 delivers");
    let (run2_id, run2_fence) = run_identity(&run2);
    let resumed_widen = ask_connected(
        &fixtures,
        &live.ready.runner,
        run2_id,
        run2_fence,
        GITHUB,
        Some(json!({"repositories": ["agentsfleet/linkwarden"], "access": "write"})),
    )
    .await;
    assert!(
        !resumed_widen.approved_by_connection,
        "resumed continuation of a fleet-started turn must still wait on a person"
    );

    fixtures.cleanup().await;
}

/// Extracts `(run_id, fencing_token)` from a delivered `RunPayload` JSON value.
fn run_identity(run: &Value) -> (Uuid7, u64) {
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

/// Commits an explicit `Waiting` or `Succeeded` report for a delivered run.
async fn report_delivered(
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

/// Attaches a reviewed decision model to `ready.runner` and funds `ready.tenant`
/// so delivered runs carry `decision` and server-derived `task_source`.
async fn attach_decision_model(
    fixtures: &Fixtures,
    ready: &Ready,
) -> afd_admin::test_util::DecisionModelFixture {
    fixtures
        .seed_wallet(&ready.tenant, crate::report_seed::DEEP_POOL)
        .await;
    let model = afd_admin::test_util::DecisionModelFixture::create(&fixtures.database)
        .await
        .expect("reviewed decision model fixture");
    decision::select(fixtures, &ready.runner, Some(&model.model.id)).await;
    model
}

/// Calls `RunService::mint` for `GITHUB` through a recording `Exchanger`,
/// returning the `Access` level requested from GitHub.
async fn mint_github_access(
    fixtures: &Fixtures,
    runner: &Uuid7,
    run_id: &Uuid7,
) -> af_fleet_runtime::config::Access {
    use std::pin::Pin;
    use std::sync::{Arc, Mutex};

    use af_fleet_runtime::config::Access;
    use afd_credential::credential::{Ask, Broker, Exchanger, Minted, Outcome};
    use afd_credential::secrets::connector::{Connector, Registry};
    use zeroize::Zeroizing;

    #[derive(Debug, Default)]
    struct Record(Mutex<Option<Access>>);

    impl Exchanger for Record {
        fn exchange<'a>(
            &'a self,
            _connector: &'a dyn Connector,
            ask: Ask<'a>,
        ) -> Pin<Box<dyn Future<Output = Outcome> + Send + 'a>> {
            let access = ask
                .binding
                .map(af_fleet_runtime::config::RepositoryBinding::access);
            *self.0.lock().expect("record lock") = access;
            Box::pin(std::future::ready(Outcome::Ok(Minted {
                token: Zeroizing::new("ghs_recorded".to_owned()),
                expires_at: af_core::clock::after(
                    af_core::clock::now(),
                    std::time::Duration::from_secs(300),
                ),
                rotated_refresh_token: None,
            })))
        }
    }

    let recorder = Arc::new(Record::default());
    let plane = afd_fleet::run::RunService {
        durable_task_reports: None,
        broker: Arc::new(Broker::new(
            Arc::new(Registry::default()),
            Arc::clone(&recorder) as Arc<dyn Exchanger>,
        )),
        ..fixtures.plane()
    };
    plane
        .mint(
            runner,
            &crate::requests::mint(run_id.as_str(), GITHUB),
            fixtures.enrolled_at(),
        )
        .await
        .expect("GitHub credential mint succeeds");
    let access = *recorder.0.lock().expect("record lock");
    access.expect("GitHub mint received a repository binding")
}

// Value: protects=repeated access requests without a checkpoint deliver the
// originating human turn in history and as server-derived RunPayload.task_source
// so task_start binds Turn 1 across any chain length; fails_when=resumes_turn_id
// stops at an intermediate continuation turn; seam=RunService::request_access +
// delivery + DurableTasks::interpret over live Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn chained_access_continuations_preserve_originating_human_turn_for_task_start() {
    crate::support::install_subscriber();
    let fixtures = Fixtures::create().await;
    let live = Live::with_request(&fixtures, &json!({"message": PRIYA_MESSAGE}).to_string()).await;
    sqlx::query("UPDATE thread.turns SET actor = 'steer:user_priya' WHERE id = $1")
        .bind(&live.ready.turn_id)
        .execute(&mut *fixtures.database.acquire().await.expect("a connection"))
        .await
        .expect("Turn 1 actor set to Priya");
    fixtures.connect_github(&live.workspace).await;
    enable_durable_tasks(&fixtures, &live.ready.runner).await;
    let model = attach_decision_model(&fixtures, &live.ready).await;

    let (run1_id, fence1) = run_identity(&live.payload);
    let first = ask_connected(
        &fixtures,
        &live.ready.runner,
        run1_id,
        fence1,
        GITHUB,
        Some(json!({"repositories": ["agentsfleet/linkwarden"], "access": "write"})),
    )
    .await;
    assert!(first.approved_by_connection);
    let _ = report_silent_waiting(&fixtures, &live).await;

    let acquired2 =
        crate::seed::select_fleet(&fixtures.runs(), &live.ready.runner, &live.ready.fleet)
            .await
            .expect("Run 2 selectable");
    let run2 = drive(&fixtures, &live.ready, acquired2)
        .await
        .expect("Run 2 delivered");
    let (run2_id, fence2) = run_identity(&run2);

    let second = ask_connected(
        &fixtures,
        &live.ready.runner,
        run2_id.clone(),
        fence2,
        GITHUB,
        Some(json!({"repositories": ["agentsfleet/docs"], "access": "write"})),
    )
    .await;
    assert!(second.approved_by_connection);
    report_delivered(&fixtures, &live.ready, &run2_id, Verdict::Waiting).await;

    let acquired3 =
        crate::seed::select_fleet(&fixtures.runs(), &live.ready.runner, &live.ready.fleet)
            .await
            .expect("Run 3 selectable");
    let run3 = drive(&fixtures, &live.ready, acquired3)
        .await
        .expect("Run 3 delivered");
    let origin = run3
        .get("history")
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .expect("Run 3 carries originating turn in history");
    assert_eq!(origin.get("actor"), Some(&json!("steer:user_priya")));
    assert_eq!(origin.get("message"), Some(&json!(PRIYA_MESSAGE)));
    assert_eq!(
        run3.get("task_source"),
        Some(&json!({
            "turn_id": live.ready.turn_id.as_str(),
            "bytes": PRIYA_MESSAGE.len(),
        }))
    );

    let (run3_id, fence3) = run_identity(&run3);
    bind_task_from_resumed_run(
        &fixtures,
        &live.ready.runner,
        &run3_id,
        fence3,
        &live.ready.turn_id,
    )
    .await;

    decision::select(&fixtures, &live.ready.runner, None).await;
    model.finish().await.expect("decision model cleaned up");
    fixtures.cleanup().await;
}

// Value: protects=on one GitHub write grant, an ordinary run gets draft-PR
// write egress rules and mints a write token, while a durable task run on the
// same grant gets no write egress rules and mints a read-only runner token;
// fails_when=deliver and mint disagree on durable-task narrowing;
// seam=delivery + RunService::mint + DurableTasks::interpret over live Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn write_grant_mints_read_only_token_and_read_rules_on_durable_task_run() {
    use af_fleet_runtime::config::Access;

    let fixtures = Fixtures::create().await;
    let live = Live::with_request(&fixtures, &json!({"message": PRIYA_MESSAGE}).to_string()).await;
    sqlx::query("UPDATE thread.turns SET actor = 'steer:user_priya' WHERE id = $1")
        .bind(&live.ready.turn_id)
        .execute(&mut *fixtures.database.acquire().await.expect("a connection"))
        .await
        .expect("Turn 1 actor set to Priya");
    fixtures.connect_github(&live.workspace).await;
    enable_durable_tasks(&fixtures, &live.ready.runner).await;

    let (run1_id, fence1) = run_identity(&live.payload);
    let first = ask_connected(
        &fixtures,
        &live.ready.runner,
        run1_id,
        fence1,
        GITHUB,
        Some(json!({"repositories": ["agentsfleet/linkwarden"], "access": "write"})),
    )
    .await;
    assert!(first.approved_by_connection);
    let _ = report_silent_waiting(&fixtures, &live).await;

    let acquired2 =
        crate::seed::select_fleet(&fixtures.runs(), &live.ready.runner, &live.ready.fleet)
            .await
            .expect("ordinary Run 2 selectable");
    let ordinary_turn = acquired2.turn_id.clone();
    let run2 = drive(&fixtures, &live.ready, acquired2)
        .await
        .expect("ordinary Run 2 delivered");
    let ordinary_branch = afd_gate::policy::repair::branch_for(ordinary_turn.as_str());
    assert!(
        run2.to_string().contains(&ordinary_branch),
        "ordinary write-bound run must carry its draft-PR write rules ({ordinary_branch})"
    );
    let (run2_id, fence2) = run_identity(&run2);
    assert_eq!(
        mint_github_access(&fixtures, &live.ready.runner, &run2_id).await,
        Access::Write,
        "ordinary run on a write grant mints a write token"
    );

    bind_task_from_resumed_run(
        &fixtures,
        &live.ready.runner,
        &run2_id,
        fence2,
        &live.ready.turn_id,
    )
    .await;
    report_delivered(&fixtures, &live.ready, &run2_id, Verdict::Succeeded).await;

    let acquired3 =
        crate::seed::select_fleet(&fixtures.runs(), &live.ready.runner, &live.ready.fleet)
            .await
            .expect("durable task Run 3 selectable");
    let task_turn = acquired3.turn_id.clone();
    let run3 = drive(&fixtures, &live.ready, acquired3)
        .await
        .expect("durable task Run 3 delivered");
    let task_branch = afd_gate::policy::repair::branch_for(task_turn.as_str());
    assert!(
        !run3.to_string().contains(&task_branch),
        "durable task run must not carry draft-PR write rules ({task_branch})"
    );
    let (run3_id, _fence3) = run_identity(&run3);
    assert_eq!(
        mint_github_access(&fixtures, &live.ready.runner, &run3_id).await,
        Access::Read,
        "durable task run on a write grant narrows runner mint to read-only"
    );

    fixtures.cleanup().await;
}

// Value: protects=a person revoking a grant after grants.request commits and
// before connection consent resolves cannot be overwritten under lock;
// fails_when=resolve_by_connection approves a grant whose status became revoked;
// seam=IntegrationGrants::request -> revoke -> Inbox::resolve_by_connection over Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connection_consent_cannot_overwrite_a_person_revocation_under_lock() {
    use afd_approval::{GrantKind, IntegrationGrants, Revocation, Wanted};

    let fixtures = Fixtures::create().await;
    let live = Live::with_request(&fixtures, &json!({"message": PRIYA_MESSAGE}).to_string()).await;
    fixtures.connect_github(&live.workspace).await;

    let grants = IntegrationGrants::new(fixtures.database.clone(), Entropy::new());
    let scope = r#"{"repositories":["agentsfleet/linkwarden"],"access":"write"}"#;
    let raised = grants
        .request(
            &live.workspace,
            &live.ready.fleet,
            Wanted {
                name: GITHUB,
                kind: GrantKind::Integration,
                scope: Some(scope),
                redirect: None,
                turn: &live.ready.turn_id,
                connection_consent: true,
            },
            fixtures.enrolled_at(),
        )
        .await
        .expect("grant card raises");
    let Requested::Raised {
        grant,
        action,
        reopened_revoked: false,
        ..
    } = raised
    else {
        unreachable!("expected fresh Raised card, got {raised:?}");
    };

    let revoked = grants
        .revoke(&live.workspace, &live.ready.fleet, &grant)
        .await
        .expect("person revoke succeeds");
    assert_eq!(revoked, Revocation::Revoked);

    let turns = Turns::new(
        fixtures.database.clone(),
        fixtures.bus().clone(),
        Entropy::new(),
    );
    let approvals =
        afd_approval::Inbox::new(fixtures.database.clone(), fixtures.bus().clone(), turns);
    let approved = approvals
        .resolve_by_connection(
            action.as_str(),
            "connection:github",
            live.ready.fleet.as_str(),
        )
        .await
        .expect("resolve_by_connection completes");
    assert!(
        !approved,
        "connection consent must refuse when a person revoked the grant before lock"
    );

    let grant_status: String =
        sqlx::query_scalar("SELECT status FROM connector.integration_grants WHERE id = $1")
            .bind(&grant)
            .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
            .await
            .expect("grant status loads");
    assert_eq!(grant_status, "revoked", "revoked grant must remain revoked");
    let gate_status: String =
        sqlx::query_scalar("SELECT status FROM fleet.approval_gates WHERE action_id = $1")
            .bind(&action)
            .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
            .await
            .expect("gate status loads");
    assert_eq!(
        gate_status, "pending",
        "gate stays unanswered for a person rather than flipping to approved"
    );

    let scope_value = json!({"repositories": ["agentsfleet/linkwarden"], "access": "write"});
    assert_retries_stay_person_gated(&fixtures, &live, &scope_value).await;
    fixtures.cleanup().await;
}

/// Retries `request_access` twice on the same turn after a person revoke and
/// asserts neither attempt auto-approves (verifying `request_grant.sql` strips
/// `connection_consent` atomically while reopening the revoked grant).
async fn assert_retries_stay_person_gated(fixtures: &Fixtures, live: &Live, scope_value: &Value) {
    let (run1_id, fence1) = run_identity(&live.payload);
    for attempt in [2_u8, 3_u8] {
        let retried = ask_connected(
            fixtures,
            &live.ready.runner,
            run1_id.clone(),
            fence1,
            GITHUB,
            Some(scope_value.clone()),
        )
        .await;
        assert!(
            !retried.approved_by_connection,
            "retry attempt {attempt} after person revoke must not auto-approve"
        );
        assert!(
            matches!(
                retried.requested,
                Requested::Pending {
                    retry_action: None,
                    ..
                }
            ),
            "retry attempt {attempt} must return Pending with retry_action: None, got {:?}",
            retried.requested
        );
    }
}

// Value: protects=retrying request_access on the same turn finishes connection
// consent after a pre-resolve failure (Pending card); fails_when=a transient
// error before resolve leaves connection consent stuck waiting on a person;
// seam=RunService::request_access -> Inbox::resolve_by_connection over Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connection_consent_recovers_after_pre_resolve_failure() {
    use afd_approval::{GrantKind, IntegrationGrants, Wanted};

    let fixtures = Fixtures::create().await;
    let live = Live::with_request(&fixtures, &json!({"message": PRIYA_MESSAGE}).to_string()).await;
    fixtures.connect_github(&live.workspace).await;
    let (run1_id, fence1) = run_identity(&live.payload);
    let scope_value = json!({"repositories": ["agentsfleet/linkwarden"], "access": "write"});
    let binding = af_fleet_runtime::config::RepositoryBinding::parse(&scope_value.to_string())
        .expect("valid scope");
    let recorded_scope = serde_json::to_string(&binding.recorded()).expect("recorded scope json");

    let grants = IntegrationGrants::new(fixtures.database.clone(), Entropy::new());
    let raised = grants
        .request(
            &live.workspace,
            &live.ready.fleet,
            Wanted {
                name: GITHUB,
                kind: GrantKind::Integration,
                scope: Some(&recorded_scope),
                redirect: None,
                turn: &live.ready.turn_id,
                connection_consent: true,
            },
            fixtures.enrolled_at(),
        )
        .await
        .expect("initial card raises");
    assert!(matches!(raised, Requested::Raised { .. }));

    let retried_pending = ask_connected(
        &fixtures,
        &live.ready.runner,
        run1_id,
        fence1,
        GITHUB,
        Some(scope_value),
    )
    .await;
    assert!(
        retried_pending.approved_by_connection,
        "retrying after a pre-resolve failure finishes connection consent"
    );
    assert!(
        matches!(
            retried_pending.requested,
            Requested::Pending {
                retry_action: Some(_),
                ..
            }
        ),
        "expected Pending with retry_action, got {:?}",
        retried_pending.requested
    );
    let continuations: i64 =
        sqlx::query_scalar("SELECT count(*) FROM thread.turns WHERE resumes_turn_id = $1")
            .bind(&live.ready.turn_id)
            .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
            .await
            .expect("continuation count loads");
    assert_eq!(continuations, 1, "retried consent landed one answer turn");

    fixtures.cleanup().await;
}

// Value: protects=retrying request_access after RESOLVE_GATE committed approval
// but writing the continuation turn failed repairs the missing answer turn;
// fails_when=Covered skips Inbox::stood repair leaving the run unresumed;
// seam=RunService::request_access -> Inbox::resolve_by_connection over Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connection_consent_repairs_lost_answer_turn_on_retry() {
    use afd_approval::{GrantKind, IntegrationGrants, Wanted};

    let fixtures = Fixtures::create().await;
    let live = Live::with_request(&fixtures, &json!({"message": PRIYA_MESSAGE}).to_string()).await;
    fixtures.connect_github(&live.workspace).await;
    let (run1_id, fence1) = run_identity(&live.payload);
    let scope_value = json!({"repositories": ["agentsfleet/linkwarden"], "access": "write"});
    let binding = af_fleet_runtime::config::RepositoryBinding::parse(&scope_value.to_string())
        .expect("valid scope");
    let recorded_scope = serde_json::to_string(&binding.recorded()).expect("recorded scope json");

    let grants = IntegrationGrants::new(fixtures.database.clone(), Entropy::new());
    let raised = grants
        .request(
            &live.workspace,
            &live.ready.fleet,
            Wanted {
                name: GITHUB,
                kind: GrantKind::Integration,
                scope: Some(&recorded_scope),
                redirect: None,
                turn: &live.ready.turn_id,
                connection_consent: true,
            },
            fixtures.enrolled_at(),
        )
        .await
        .expect("card raises");
    let Requested::Raised { action, .. } = raised else {
        unreachable!("expected Raised card, got {raised:?}");
    };
    let refusing_turns = Turns::new(
        fixtures.database.clone(),
        fixtures.bus().clone(),
        Entropy::new(),
    )
    .with_budgets(afd_turns::Budgets {
        deployment_backlog: 0,
    });
    let refusing = afd_approval::Inbox::new(
        fixtures.database.clone(),
        fixtures.bus().clone(),
        refusing_turns,
    );
    let _ = refusing
        .resolve_by_connection(
            action.as_str(),
            "connection:github",
            live.ready.fleet.as_str(),
        )
        .await
        .expect_err("zero-backlog ledger refuses continuation after RESOLVE_GATE commits");

    let retried_covered = ask_connected(
        &fixtures,
        &live.ready.runner,
        run1_id,
        fence1,
        GITHUB,
        Some(scope_value),
    )
    .await;
    assert!(
        retried_covered.approved_by_connection,
        "retrying after a lost answer turn repairs it and returns approved"
    );
    assert!(
        matches!(
            retried_covered.requested,
            Requested::Covered {
                approved_on_turn: Some(_),
                ..
            }
        ),
        "expected Covered with approved_on_turn, got {:?}",
        retried_covered.requested
    );
    let repaired: i64 =
        sqlx::query_scalar("SELECT count(*) FROM thread.turns WHERE resumes_turn_id = $1")
            .bind(&live.ready.turn_id)
            .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
            .await
            .expect("continuation count loads");
    assert_eq!(repaired, 1, "repaired answer turn must land once");

    fixtures.cleanup().await;
}
