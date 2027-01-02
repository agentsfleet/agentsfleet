//! A check that finishes after the report read the head, but before its wait
//! is armed, finds no waiting task to wake; the read after arming wakes it.

use af_wire::durable_task::DurableTaskState;

use super::{
    super::{
        super::fixture::{Case, exercise, id},
        fixture::Decisions,
        github_authority, publication_refusal,
    },
    capture, completed,
    support::{Observation, counts, decision, observe},
};
use afd_fleet::test_util::github::Server;

// Value: protects=a WAIT whose checks finish while the report commits still
// wakes its task once; fails_when=the report stops reading the head after the
// arming commit, or that read wakes the task twice; why_new=the delivery that
// lands between the report's read and its commit found no waiting task, and
// the task waited forever; seam=the production report over live Postgres, the
// GitHub fixture answering pending checks, then finished ones.
#[tokio::test]
async fn a_check_that_finishes_while_the_wait_is_armed_still_wakes_the_task() {
    exercise(async |case| Box::pin(finished_while_arming(case, Observation::Success)).await).await;
}

// Value: protects=a check another app posts (Vercel, Greptile) that finishes
// while the wait is armed wakes the task as an Actions run does; fails_when=the
// post-arming read counts only Actions runs; seam=as above, the finished check
// posted by `vercel`.
#[tokio::test]
async fn a_check_finished_before_arming_wakes_the_task() {
    exercise(async |case| {
        Box::pin(finished_while_arming(case, Observation::ExternalSuccess)).await;
    })
    .await;
}

async fn finished_while_arming(case: &Case, finished: Observation) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let server = Server::start(vec![]).await;
    let tasks = github_authority::tasks(&fixture, &server).await;
    let _target = publication_refusal::prepared(case, task.clone()).await;
    let (checkpoint, _saved) = capture(&fixture, &task).await;
    let semantic = decision(&fixture, task.clone(), &checkpoint).await;
    let durable_task_id = id(&semantic.durable_task.durable_task_id);
    // The report reads the checks running; they finish before the wait is armed.
    observe(&server, Observation::Pending);
    observe(&server, finished);
    assert_eq!(
        completed(case, &tasks, semantic).await,
        DurableTaskState::Ready
    );
    let (continuations, generation, live_waits, _, _) = counts(case, &durable_task_id).await;
    assert_eq!(
        (continuations, generation, live_waits),
        (1, 3, 0),
        "one continuation past the wait, and no wait left armed"
    );
    server.finish().await;
    fixture.model.finish().await.expect("model cleanup");
}

// Value: protects=a published task that settles Blocked reads zero GitHub checks,
// arms no wait, and never triggers a self-wake loop in announce -> recheck;
// fails_when=Blocked reads checks or arms a wait; seam=production publication
// + Blocked report over live Postgres and GitHub fixture.
#[tokio::test]
async fn test_integration_a_blocked_publisher_with_settled_checks_arms_no_wait_and_does_not_recheck()
 {
    exercise(async |case| {
        Box::pin(assert_settled_blocked_arms_nothing(case)).await;
    })
    .await;
}

async fn assert_settled_blocked_arms_nothing(case: &Case) {
    use super::super::{publication_refusal::prepared, publication_transport::script};
    use af_wire::durable_task::{DurableTaskDisposition, DurableTaskReport};
    use afd_fleet::durable_task::DurableTaskLifecycle as _;

    let fixture = Decisions::create(case).await;
    let server = Server::start(vec![]).await;
    let version = fixture.bind_goal().await;
    let tasks = github_authority::publisher(&fixture, &server).await;
    let input = garde::Unvalidated::new(prepared(case, version.clone()).await)
        .validate()
        .expect("bounded publication");
    script(&server);
    tasks
        .publish_effect(case.run(), &input)
        .await
        .expect("native publication");
    let task = id(&version.durable_task_id);
    let report = DurableTaskReport {
        durable_task: version,
        disposition: DurableTaskDisposition::Blocked,
        decision_call_id: None,
        checkpoint_id: None,
        covered_input_sequence: 0,
        effect_watermark: 1,
    };
    assert_eq!(
        completed(case, &tasks, report).await,
        DurableTaskState::Blocked
    );
    let (continuations, cont_gen, live_waits, _, _) = counts(case, &task).await;
    assert_eq!(
        (continuations, cont_gen, live_waits),
        (0, 0, 0),
        "Blocked report stages no continuation and arms no wait"
    );
    server.finish().await;
    fixture.model.finish().await.expect("model cleanup");
}

// Value: protects=a WAIT report on a head whose checks already settled identically
// to the recorded wait_state transitions Blocked ("wait_already_settled") instead
// of looping Waiting -> Ready -> Waiting forever; fails_when=evidence ignores
// snapshot.dependency or continue_ready fails to record settled checks;
// seam=production report over live Postgres and GitHub fixture.
async fn run_settled_wait(
    case: &Case,
    seed: Option<(&Option<String>, &serde_json::Value)>,
    expected_state: DurableTaskState,
    expected_counts: (i64, i64),
) -> (Option<String>, serde_json::Value) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let server = Server::start(vec![]).await;
    let tasks = github_authority::tasks(&fixture, &server).await;
    let _target = publication_refusal::prepared(case, task.clone()).await;
    let (checkpoint, _saved) = capture(&fixture, &task).await;
    let semantic = decision(&fixture, task.clone(), &checkpoint).await;
    let durable_task_id = id(&semantic.durable_task.durable_task_id);
    if let Some((wait_head, wait_state)) = seed {
        let mut conn = case.held.fixtures.database.acquire().await.expect("conn");
        sqlx::query(
            "UPDATE fleet.tasks SET wait_head = $2, wait_state = $3, wait_cancelled_at = now() WHERE id = $1",
        )
        .bind(&durable_task_id)
        .bind(wait_head)
        .bind(wait_state)
        .execute(&mut *conn)
        .await
        .expect("seed recorded settled checks");
    }
    observe(&server, Observation::Success);
    assert_eq!(completed(case, &tasks, semantic).await, expected_state);
    let (continuations, _, live_waits, _, _) = counts(case, &durable_task_id).await;
    assert_eq!((continuations, live_waits), expected_counts);
    let mut conn = case.held.fixtures.database.acquire().await.expect("conn");
    let (wait_head, wait_state, cancelled): (Option<String>, serde_json::Value, bool) =
        sqlx::query_as(
            "SELECT wait_head, wait_state, wait_cancelled_at IS NOT NULL FROM fleet.tasks WHERE id = $1",
        )
        .bind(&durable_task_id)
        .fetch_one(&mut *conn)
        .await
        .expect("recorded settled wait");
    assert!(cancelled, "recorded settlement stamps wait_cancelled_at");
    server.finish().await;
    fixture.model.finish().await.expect("model cleanup");
    (wait_head, wait_state)
}

#[tokio::test]
async fn test_integration_repeated_wait_on_already_settled_head_blocks_without_looping() {
    let mut recorded: Option<(Option<String>, serde_json::Value)> = None;
    exercise(async |case| {
        let (wait_head, wait_state) = Box::pin(run_settled_wait(
            case,
            None,
            DurableTaskState::Ready,
            (1, 0),
        ))
        .await;
        assert_eq!(wait_head.as_deref(), Some("0".repeat(40).as_str()));
        recorded = Some((wait_head, wait_state));
    })
    .await;

    let (wait_head, wait_state) = recorded.expect("first run recorded settlement");
    exercise(async |case| {
        let _ = Box::pin(run_settled_wait(
            case,
            Some((&wait_head, &wait_state)),
            DurableTaskState::Blocked,
            (0, 0),
        ))
        .await;
    })
    .await;
}

/// The poll has read both checks before webhook A arrives. A stale pending
/// response must not erase A, and a stale settled response must not wake early.
pub(super) async fn pass_during_poll(case: &Case, settled: bool) {
    use super::aggregation::{push_pr_checks, read_armed_ids};
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let server = Server::start(vec![]).await;
    let tasks = github_authority::tasks(&fixture, &server).await;
    let _target = publication_refusal::prepared(case, task.clone()).await;
    let (checkpoint, _) = capture(&fixture, &task).await;
    let semantic = decision(&fixture, task, &checkpoint).await;
    let task = id(&semantic.durable_task.durable_task_id);
    let pending = [
        ("a", 101, "in_progress", None),
        ("b", 102, "in_progress", None),
    ];
    push_pr_checks(&server, &pending);
    push_pr_checks(&server, &pending);
    assert_eq!(
        completed(case, &tasks, semantic).await,
        DurableTaskState::Waiting
    );
    let passed = [
        ("a", 101, "completed", Some("success")),
        ("b", 102, "completed", Some("success")),
    ];
    push_pr_checks(&server, if settled { &passed } else { &pending });
    let scope = CheckScope {
        workspace: case.held.acquired.opened.tenant_id.clone(),
        target: read_armed_ids(case, &task).await,
    };
    scope.deliver_during_status(&tasks, &server);
    verify_rescheduled(case, &tasks, &task).await;
    assert_eq!(
        scope.pass(&tasks, "b", 102).await,
        1,
        "B completes A without another poll"
    );
    let (continuations, generation, waits, _, _) = counts(case, &task).await;
    assert_eq!((continuations, generation, waits), (1, 3, 0));
    server.finish().await;
    fixture.model.finish().await.expect("model cleanup");
}

async fn verify_rescheduled(case: &Case, tasks: &super::DurableTasks, task: &af_core::id::Uuid7) {
    use super::aggregation::age_wait_recheck_timer;
    use afd_cron::{TimerOutcome, timer::claim::claim_batch};
    age_wait_recheck_timer(case, task).await;
    let timer = claim_batch(&case.held.fixtures.database)
        .await
        .expect("claim")
        .into_iter()
        .find(|timer| timer.durable_task_id.as_ref() == Some(task))
        .expect("timer");
    assert!(matches!(
        tasks.recheck_wait(&timer).await.expect("slow poll"),
        TimerOutcome::RescheduleAt(_)
    ));
}

#[derive(Clone)]
struct CheckScope {
    workspace: af_core::id::Uuid7,
    target: (u64, u64),
}

impl CheckScope {
    fn deliver_during_status(&self, tasks: &super::DurableTasks, server: &Server) {
        let (scope, tasks) = (self.clone(), tasks.clone());
        server.observe_requests(move |_, path| {
            let (scope, tasks) = (scope.clone(), tasks.clone());
            async move {
                if path.ends_with("/status") {
                    assert_eq!(scope.pass(&tasks, "a", 101).await, 0);
                }
            }
        });
    }

    async fn pass(&self, tasks: &super::DurableTasks, name: &str, id: u64) -> usize {
        use afd_fleet::durable_task::{
            DeliveredCheck, DurableTaskCheck, DurableTaskLifecycle as _,
        };
        tasks
            .wake_on_check(&DurableTaskCheck {
                workspace_id: &self.workspace,
                repository_id: self.target.0,
                installation_id: self.target.1,
                head: &"0".repeat(40),
                delivery: name,
                check: Some(DeliveredCheck {
                    id,
                    name,
                    app: "github-actions",
                    status: "completed",
                    conclusion: Some("success"),
                }),
            })
            .await
            .expect("passing webhook")
    }
}
