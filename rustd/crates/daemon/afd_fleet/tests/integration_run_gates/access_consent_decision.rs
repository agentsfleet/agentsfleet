//! A goal check from a run the GitHub connection resumed reserves its decision
//! call against Turn 1, the waiting turn its answer chain started from.
//!
//! `issue.sql` locks the named source and re-checks it. Turn 1 is neither Run
//! 2's head nor assigned to it, so only the waiting-source arm admits it: a
//! waiting turn that starts the run's question-answer chain. The run's own
//! answer turn is refused before any call is written.

use std::sync::Arc;

use af_core::clock;
use af_crypto::{entropy::Entropy, secret::Kek};
use af_wire::durable_task::{
    DecisionAssessment, DecisionDurableTaskVersion, DecisionReservationInput,
};
use afd_admin::test_util::DecisionModelFixture;
use afd_db::test_util::mint_id;
use afd_fleet::durable_task::{
    DurableTaskDependencies, DurableTaskLifecycle as _, DurableTaskRefusal, DurableTaskRun,
    DurableTasks,
};
use afd_vault::{Kind, SecretBody, SecretName, Vault};
use serde_json::{Value, json, value::RawValue};

use super::access::Live;
use super::access_consent::{
    approve_linkwarden_and_wait, bind_task_from_resumed_run, deliver_next, priya_with_tasks,
    run_identity, turns,
};
use super::*;
use crate::report_seed::FIXTURE_KEK_HEX;

/// The vault bag the platform-admin workspace keeps a decision call's key in.
const DECISION_KEY_BAG: &str = "decision-typesafe";

/// The status a newly issued reservation's document carries.
const DISPATCH: &str = "dispatch";

// Value: protects=a run resumed by the connection's answer reserves its goal
// check against Turn 1, the waiting origin of its answer chain, and the call
// records Turn 1 as its source; fails_when=issue.sql's waiting-source arm is
// dropped and the locked re-check refuses the settled origin, or the call
// records another source; seam=DurableTasks::reserve_decision over issue.sql
// on live Postgres and NATS.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_resumed_run_reserves_its_goal_check_on_the_waiting_origin() {
    let fixtures = Fixtures::create().await;
    let resumed = Box::pin(Resumed::create(&fixtures)).await;
    let origin = &resumed.live.ready.turn_id;
    assert_eq!(
        status_of(&fixtures, origin).await,
        af_core::turn::status::WAITING
    );

    let reserved = resumed
        .reserve(origin)
        .await
        .expect("the waiting origin is the goal check's source");
    assert_eq!(reserved, (true, DISPATCH.to_owned()));
    assert_eq!(sources(&fixtures, &resumed.run).await, vec![origin.clone()]);

    resumed.finish(fixtures).await;
}

// Value: protects=TEST-NEG near miss: Run 2's own answer turn is unsettled and
// the run's head, which the locked re-check's first arm alone admits, yet it is
// not the task's source; fails_when=a goal check accepts any turn the run holds
// rather than its chain's origin, or a refused check writes a call;
// seam=DurableTasks::reserve_decision over context.sql and the ownership read.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_resumed_run_cannot_reserve_on_its_own_answer_turn() {
    let fixtures = Fixtures::create().await;
    let resumed = Box::pin(Resumed::create(&fixtures)).await;

    let refused = resumed
        .reserve(&resumed.answer)
        .await
        .expect_err("the answer turn is not the goal check's source");
    assert_eq!(refused.code(), DurableTaskRefusal::InvalidTarget.code());
    assert_eq!(sources(&fixtures, &resumed.run).await, Vec::<Uuid7>::new());

    resumed.finish(fixtures).await;
}

/// Run 2 of Priya's request, resumed by the connection's answer and attached
/// to a task bound on Turn 1, with the decision model and key it reserves with.
struct Resumed {
    live: Live,
    model: DecisionModelFixture,
    tasks: DurableTasks,
    /// Run 2.
    run: Uuid7,
    fence: u64,
    /// The answer turn Run 2 was assigned for.
    answer: Uuid7,
    task: Uuid7,
}

impl Resumed {
    async fn create(fixtures: &Fixtures) -> Self {
        let live = priya_with_tasks(fixtures).await;
        let model = attach_decision_model(fixtures, &live.ready).await;
        approve_linkwarden_and_wait(fixtures, &live).await;
        let (answer, delivered) =
            deliver_next(fixtures, &live.ready, "Run 2 selectable", "Run 2 delivered").await;
        assert!(
            delivered.get("decision").is_some(),
            "Run 2 holds a decision profile"
        );
        let (run, fence) = run_identity(&delivered);
        let origin = &live.ready.turn_id;
        let task =
            bind_task_from_resumed_run(fixtures, &live.ready.runner, &run, fence, origin).await;
        let tasks = deciding_tasks(fixtures, &live.workspace).await;
        // A binding leaves its run unbound; a goal check is a task run's.
        let attached = tasks
            .attach_run(&run, &task, 1)
            .await
            .expect("Run 2 attaches");
        assert!(attached, "the bound task takes Run 2");
        Self {
            live,
            model,
            tasks,
            run,
            fence,
            answer,
            task,
        }
    }

    /// Reserves a goal check of the bound task from Run 2 naming `source`, and
    /// answers whether it issued and the status its document carries.
    async fn reserve(&self, source: &Uuid7) -> afd_fleet::Result<(bool, String)> {
        let input = garde::Unvalidated::new(DecisionReservationInput {
            operation_id: mint_id().into(),
            fencing_token: self.fence,
            source_turn_id: source.to_string(),
            assessment: DecisionAssessment::Goal {
                action_group_id: mint_id().into(),
            },
            durable_task: Some(DecisionDurableTaskVersion {
                durable_task_id: self.task.to_string(),
                generation: 1,
            }),
            retry_of: None,
            evidence: json!({"observation": "current head and checks"}),
        })
        .validate()
        .expect("a bounded goal check");
        let run = DurableTaskRun {
            runner_id: &self.live.ready.runner,
            run_id: &self.run,
            fencing_token: self.fence,
        };
        let (issued, body) = self.tasks.reserve_decision(run, &input).await?.into_parts();
        let body: Value = serde_json::from_str(&body).expect("a reservation document");
        let status = body.get("status").and_then(Value::as_str);
        Ok((issued, status.expect("a reservation status").to_owned()))
    }

    /// Unselects and removes the decision model, then cleans the fixtures
    /// while Run 1's platform default is still held.
    async fn finish(self, fixtures: Fixtures) {
        decision::select(&fixtures, &self.live.ready.runner, None).await;
        self.model
            .finish()
            .await
            .expect("decision model cleaned up");
        fixtures.cleanup().await;
    }
}

/// Funds `ready.tenant` and selects a reviewed decision model on its runner,
/// so the next delivered run carries a decision profile.
pub(super) async fn attach_decision_model(
    fixtures: &Fixtures,
    ready: &Ready,
) -> DecisionModelFixture {
    fixtures
        .seed_wallet(&ready.tenant, crate::report_seed::DEEP_POOL)
        .await;
    let model = DecisionModelFixture::create(&fixtures.database)
        .await
        .expect("reviewed decision model fixture");
    decision::select(fixtures, &ready.runner, Some(&model.model.id)).await;
    model
}

/// The durable-task verbs with `admin` as the platform-admin workspace, its
/// decision key sealed under the lane's key.
async fn deciding_tasks(fixtures: &Fixtures, admin: &Uuid7) -> DurableTasks {
    let kek = Kek::from_hex(FIXTURE_KEK_HEX).expect("the lane key is well formed");
    let vault = Vault::new(fixtures.database.clone(), Arc::new(kek), Entropy::new());
    let body = json!({"api_key": format!("decision-fixture-{admin}")}).to_string();
    let body = RawValue::from_string(body).expect("a synthetic key body");
    vault
        .create(
            admin,
            &SecretName::parse(DECISION_KEY_BAG).expect("a bag name"),
            &SecretBody::parse(&body, Kind::PlatformKey).expect("a secret object"),
            clock::now(),
        )
        .await
        .expect("the platform decision key");
    let plane = fixtures.plane_with_approvals();
    let mut dependencies = DurableTaskDependencies::from(&plane);
    dependencies.admin_workspace = Some(admin.clone());
    DurableTasks::new(plane.runs, turns(fixtures), dependencies)
}

/// The status `turn` is in.
async fn status_of(fixtures: &Fixtures, turn: &Uuid7) -> String {
    sqlx::query_scalar(
        "SELECT status FROM loops.active_turns WHERE id = $1 \
         UNION ALL \
         SELECT status FROM loops.done_turns WHERE id = $1",
    )
    .bind(turn)
    .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("the turn's status")
}

/// The source turn of every decision call `run` issued.
async fn sources(fixtures: &Fixtures, run: &Uuid7) -> Vec<Uuid7> {
    sqlx::query_scalar(
        "SELECT source_turn_id FROM runner.decision_calls WHERE original_run_id = $1",
    )
    .bind(run)
    .fetch_all(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("the run's decision calls")
}
