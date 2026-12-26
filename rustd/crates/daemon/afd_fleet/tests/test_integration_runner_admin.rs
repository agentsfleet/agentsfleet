//! Operator mutations against live Postgres.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use crate::requests;
use crate::support;
use std::borrow::Cow;
use std::sync::Arc;

use af_core::id::Uuid7;
use af_wire::runner::{AssignedPolicy, CapabilityReport, NetworkPolicy, SandboxTier};
use afd_api_wire::admin::{AdminState, RunnerAdminAction};
use afd_runner::RunnerEdit;
use tokio::sync::Barrier;

use self::requests::enrolment;
use self::support::Fixtures;
use crate::rows::Row;

const ACTOR: &str = "fixture:platform-operator";

/// Enrols one development runner at the fixture instant and returns its id.
async fn enrol(fixtures: &Fixtures) -> Uuid7 {
    fixtures
        .runners()
        .register(
            &enrolment(SandboxTier::Firecracker, NetworkPolicy::AllowAll, 1),
            "fixture:platform-operator",
            fixtures.enrolled_at(),
        )
        .await
        .expect("the runner enrols")
        .runner_id
}

/// Applies `action` to `runner` as [`ACTOR`], `offset` milliseconds after
/// enrolment.
async fn transition(
    fixtures: &Fixtures,
    runner: &Uuid7,
    action: RunnerAdminAction,
    offset: i64,
) -> afd_runner::Result<AdminState> {
    fixtures
        .runners()
        .platform()
        .transition(
            runner,
            action,
            ACTOR,
            af_core::clock::after(
                fixtures.enrolled_at(),
                std::time::Duration::from_millis(
                    u64::try_from(offset).expect("a fixture span is not negative"),
                ),
            ),
        )
        .await
}

#[tokio::test]
async fn test_runner_admin_transitions() {
    let fixtures = Fixtures::create().await;
    let enrolled = enrol(&fixtures).await;
    let runner = enrolled.clone();

    transition(&fixtures, &enrolled, RunnerAdminAction::Cordon, 1)
        .await
        .expect("an active runner may be cordoned");
    transition(&fixtures, &enrolled, RunnerAdminAction::Cordon, 2)
        .await
        .expect("repeating a transition is idempotent");
    transition(&fixtures, &enrolled, RunnerAdminAction::Revoke, 3)
        .await
        .expect("a cordoned runner may be revoked");

    let refused = transition(&fixtures, &enrolled, RunnerAdminAction::Drain, 4)
        .await
        .expect_err("revocation is terminal");
    assert!(refused.is_rejected());
    assert_eq!(
        fixtures.text(Row::Runner(&runner), "status").await,
        Some("revoked".to_owned())
    );
    assert_eq!(
        fixtures.events(&runner).await,
        vec![
            "runner_registered".to_owned(),
            "runner_cordoned".to_owned(),
            "runner_revoked".to_owned(),
        ],
        "each real transition appends one event; repeats and refusals append none"
    );
    assert_eq!(
        fixtures.event_actors(&runner).await,
        vec![ACTOR.to_owned(), ACTOR.to_owned(), ACTOR.to_owned()],
        "the registration, the cordon and the revoke each name who did them"
    );

    fixtures.cleanup().await;
}

#[tokio::test]
async fn concurrent_identical_transitions_append_one_event() {
    let fixtures = Fixtures::create().await;
    let enrolled = enrol(&fixtures).await;
    let gate = Arc::new(Barrier::new(3));
    let cordoned_at =
        af_core::clock::after(fixtures.enrolled_at(), std::time::Duration::from_millis(1));
    let mut tasks = Vec::new();
    for actor in ["fixture:operator-a", "fixture:operator-b"] {
        let runners = fixtures.runners().clone();
        let runner = enrolled.clone();
        let ready = Arc::clone(&gate);
        tasks.push(tokio::spawn(async move {
            ready.wait().await;
            runners
                .platform()
                .transition(&runner, RunnerAdminAction::Cordon, actor, cordoned_at)
                .await
        }));
    }
    gate.wait().await;
    for task in tasks {
        assert_eq!(
            task.await
                .expect("the transition task completes")
                .expect("identical transitions are idempotent"),
            AdminState::Cordoned
        );
    }
    assert_eq!(
        fixtures.events(&enrolled).await,
        vec!["runner_registered".to_owned(), "runner_cordoned".to_owned(),],
        "the row lock lets only one contender append the state-change event"
    );

    fixtures.cleanup().await;
}

fn reassignment(worker_count: u32) -> AssignedPolicy<'static> {
    AssignedPolicy {
        decision_model_id: None,
        durable_tasks_enabled: af_wire::test_util::DURABLE_TASKS_DEFAULT_ENABLED,
        sandbox_tier: SandboxTier::Firecracker,
        network_policy: NetworkPolicy::AllowListEgress,
        registry_allowlist: vec![Cow::Borrowed("registry.npmjs.org")],
        worker_count,
    }
}

#[tokio::test]
async fn test_runner_policy_assignment_is_atomic_idempotent_and_reconciled() {
    let fixtures = Fixtures::create().await;
    let enrolled = enrol(&fixtures).await;
    let runner = &enrolled;

    // The column's largest number, which a larger one is stored as.
    let most = af_core::limits::MAX_WORKERS;
    let first = assign(&fixtures, &enrolled, &reassignment(u32::MAX), 1)
        .await
        .expect("a live runner accepts a safe assignment");
    assert_eq!(
        first,
        Some(most),
        "the reply carries the clamped worker count"
    );
    assert_eq!(
        fixtures
            .text(Row::Runner(runner), "worker_count")
            .await
            .as_deref(),
        Some(most.to_string().as_str())
    );
    assert_degraded(&fixtures, runner, "true", Some("no capability report")).await;

    assign(&fixtures, &enrolled, &reassignment(most), 2)
        .await
        .expect("repeating stored values is a successful no-op");
    assert_eq!(
        fixtures.events(runner).await,
        vec!["runner_registered", "runner_policy_assigned"]
    );

    store_full_capability(&fixtures, runner).await;

    let mut changed = reassignment(2);
    changed.registry_allowlist.push(Cow::Borrowed("pypi.org"));
    assign(&fixtures, &enrolled, &changed, 3)
        .await
        .expect("the updated assignment reconciles with stored capability");
    assert_degraded(&fixtures, runner, "false", None).await;

    fixtures.cleanup().await;
}

/// Assigns `policy` to `runner`, `offset` milliseconds after enrolment,
/// answering the worker count as stored.
async fn assign(
    fixtures: &Fixtures,
    runner: &Uuid7,
    policy: &AssignedPolicy<'_>,
    offset: i64,
) -> afd_runner::Result<Option<u32>> {
    let edit = RunnerEdit {
        assigned_policy: Some(policy),
        labels: None,
    };
    fixtures
        .runners()
        .platform()
        .edit(
            runner,
            edit,
            af_core::clock::after(
                fixtures.enrolled_at(),
                std::time::Duration::from_millis(
                    u64::try_from(offset).expect("a fixture span is not negative"),
                ),
            ),
        )
        .await
        .map(|stored| stored.assigned_policy.map(|policy| policy.worker_count))
}

/// Asserts the runner row's degraded flag and the reason it records.
async fn assert_degraded(
    fixtures: &Fixtures,
    runner: &Uuid7,
    degraded: &str,
    reason: Option<&str>,
) {
    assert_eq!(
        fixtures
            .text(Row::Runner(runner), "(degraded_reason IS NOT NULL)")
            .await
            .as_deref(),
        Some(degraded)
    );
    assert_eq!(
        fixtures
            .text(Row::Runner(runner), "degraded_reason")
            .await
            .as_deref(),
        reason
    );
}

/// Stores a capability report that can enforce every assigned posture, as a
/// heartbeat from a fully capable host would.
async fn store_full_capability(fixtures: &Fixtures, runner: &Uuid7) {
    let capability = serde_json::to_string(&CapabilityReport {
        durable_tasks_v1: false,
        build_id: None,
        engine: af_wire::runner::SandboxEngine::Firecracker,
        isolation: af_wire::runner::Isolation::HardwareVm,
        kvm: af_wire::runner::Kvm::Usable,
        sandboxes_max: None,
    })
    .expect("the capability fixture serializes");
    let mut connection = fixtures
        .database
        .acquire()
        .await
        .expect("a pooled connection");
    sqlx::query("UPDATE runner.runners SET capability_report = $2::jsonb WHERE id = $1")
        .bind(runner)
        .bind(capability)
        .execute(&mut *connection)
        .await
        .expect("the capability fixture lands");
    drop(connection);
}

#[tokio::test]
async fn test_runner_policy_assignment_refuses_revocation() {
    let fixtures = Fixtures::create().await;
    let enrolled = enrol(&fixtures).await;
    transition(&fixtures, &enrolled, RunnerAdminAction::Revoke, 1)
        .await
        .expect("the runner is revoked");

    let refused = assign(&fixtures, &enrolled, &reassignment(3), 2)
        .await
        .expect_err("revocation is terminal for policy assignment");
    assert!(refused.is_rejected());

    fixtures.cleanup().await;
}

// Value: protects=an operator lifts the cordon they set, with one history row;
// fails_when=uncordon is missing or writes no `runner_uncordoned`;
// seam=`RunnerScope::transition` over live Postgres.
#[tokio::test]
async fn uncordon_returns_a_cordoned_runner_to_active() {
    let fixtures = Fixtures::create().await;
    let runner = enrol(&fixtures).await;

    transition(&fixtures, &runner, RunnerAdminAction::Cordon, 1)
        .await
        .expect("an active runner may be cordoned");
    let lifted = transition(&fixtures, &runner, RunnerAdminAction::Uncordon, 2)
        .await
        .expect("a cordoned runner may be uncordoned");

    assert_eq!(lifted, AdminState::Active);
    assert_eq!(
        fixtures.text(Row::Runner(&runner), "status").await,
        Some("active".to_owned())
    );
    assert_eq!(
        fixtures.events(&runner).await,
        vec![
            "runner_registered".to_owned(),
            "runner_cordoned".to_owned(),
            "runner_uncordoned".to_owned(),
        ]
    );
    transition(&fixtures, &runner, RunnerAdminAction::Drain, 3)
        .await
        .expect("an active runner may be drained");
    assert_eq!(
        transition(&fixtures, &runner, RunnerAdminAction::Undrain, 4)
            .await
            .expect("a draining runner may be undrained"),
        AdminState::Active
    );
    assert_eq!(
        fixtures.events(&runner).await.last().map(String::as_str),
        Some("runner_undrained")
    );
    fixtures.cleanup().await;
}

// Value: protects=uncordon lifts only a cordon: it never revives a revoked
// runner and never ends a drain; fails_when=the from-state guard is dropped;
// seam=`RunnerScope::transition` over live Postgres.
#[tokio::test]
async fn uncordon_leaves_a_revoked_or_active_runner_unchanged() {
    let fixtures = Fixtures::create().await;
    let active = enrol(&fixtures).await;
    let revoked = enrol(&fixtures).await;
    let draining = enrol(&fixtures).await;

    assert_eq!(
        transition(&fixtures, &active, RunnerAdminAction::Uncordon, 1)
            .await
            .expect("uncordon on an active runner is a no-op"),
        AdminState::Active
    );
    transition(&fixtures, &revoked, RunnerAdminAction::Revoke, 2)
        .await
        .expect("a runner may be revoked");
    let refused = transition(&fixtures, &revoked, RunnerAdminAction::Uncordon, 3)
        .await
        .expect_err("revocation stays terminal");
    assert!(refused.is_rejected());
    transition(&fixtures, &draining, RunnerAdminAction::Drain, 4)
        .await
        .expect("a runner may be drained");
    assert_eq!(
        transition(&fixtures, &draining, RunnerAdminAction::Uncordon, 5)
            .await
            .expect("uncordon on a draining runner is a no-op"),
        AdminState::Draining,
        "the caller is told the state the runner stayed in"
    );

    assert_eq!(
        fixtures.events(&active).await,
        vec!["runner_registered".to_owned()]
    );
    assert_eq!(
        fixtures.events(&revoked).await,
        vec!["runner_registered".to_owned(), "runner_revoked".to_owned()]
    );
    assert_eq!(
        fixtures.events(&draining).await,
        vec!["runner_registered".to_owned(), "runner_draining".to_owned()]
    );
    assert_eq!(
        fixtures.text(Row::Runner(&revoked), "status").await,
        Some("revoked".to_owned())
    );
    fixtures.cleanup().await;
}
