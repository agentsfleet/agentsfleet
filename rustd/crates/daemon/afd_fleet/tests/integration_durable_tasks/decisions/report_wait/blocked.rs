//! A task that published and then blocked still hears the checks on the head
//! it published: the first finished check wakes it once, beside every task
//! waiting on that head. A blocked task that never published hears nothing.

use af_core::id::Uuid7;
use af_wire::durable_task::{
    DecisionDurableTaskVersion, DurableTaskDisposition, DurableTaskReport, DurableTaskState,
};
use afd_fleet::durable_task::{DurableTaskCheck, DurableTaskLifecycle as _, DurableTasks};
use serde_json::json;

use super::{
    super::{
        super::fixture::{Case, exercise, id},
        fixture::Decisions,
        github_authority,
        publication_refusal::prepared,
        publication_transport::script,
    },
    completed,
};
use afd_fleet::test_util::github::Server;

/// The head the fixture pull request starts at.
const OLD: &str = "0000000000000000000000000000000000000000";
/// The commit the task's publication leaves at the pull request's head.
const PUBLISHED: &str = "3333333333333333333333333333333333333333";

// Value: protects=a task that published and blocked is woken by the first
// finished check on its published head, once; fails_when=a blocked publisher
// arms no wait, the wake refuses a blocked task, or a second check wakes it
// again; seam=the production publication, report and check wake over live
// Postgres and the GitHub fixture.
#[tokio::test]
async fn integration_a_blocked_task_that_published_wakes_once() {
    exercise(async |case| {
        let fixture = Decisions::create(case).await;
        let server = Server::start(vec![]).await;
        let (task, tasks) = Box::pin(published_and_blocked(&fixture, &server)).await;
        let blocked = generation(case, &task).await;
        assert_eq!(heard(case, &tasks, &task, PUBLISHED, "first").await, 1);
        assert_eq!(status(case, &task).await, "ready");
        assert_eq!(generation(case, &task).await, blocked + 1);
        assert_eq!(heard(case, &tasks, &task, PUBLISHED, "second").await, 0);
        assert_eq!(generation(case, &task).await, blocked + 1);
        server.finish().await;
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}

// Value: protects=a check on a head wakes every task waiting on it, a blocked
// publisher beside a waiting task; fails_when=the wake lists one state only;
// seam=the production check wake over live Postgres, the second task moved
// onto the head and waiting as a moved head leaves it.
#[tokio::test]
async fn integration_every_task_waiting_on_a_head_wakes() {
    exercise(async |case| {
        let fixture = Decisions::create(case).await;
        let server = Server::start(vec![]).await;
        // Bound while the fixture run can still bind; the first task's report
        // releases it.
        let second = second_goal(case).await;
        let (first, tasks) = Box::pin(published_and_blocked(&fixture, &server)).await;
        wait_beside(case, &second, &first).await;
        assert_eq!(heard(case, &tasks, &first, PUBLISHED, "both").await, 2);
        assert_eq!(status(case, &first).await, "ready");
        assert_eq!(status(case, &second).await, "ready");
        server.finish().await;
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}

// Value: protects=a blocked task that never published reads no head and keeps
// no wait, so no check wakes it; fails_when=any stop reads the head and arms a
// wait, or an earlier wait survives the stop; seam=the production report and
// check wake over live Postgres, the head's checks scripted so a read would arm.
#[tokio::test]
async fn integration_a_blocked_task_that_never_published_hears_no_check() {
    exercise(async |case| {
        let fixture = Decisions::create(case).await;
        let server = Server::start(vec![]).await;
        let version = fixture.bind_goal().await;
        // Configured after the binding, which takes the installation onto its target.
        let tasks = github_authority::tasks(&fixture, &server).await;
        let task = id(&version.durable_task_id);
        arm_earlier_wait(case, &task).await;
        pending(&server, OLD);
        pending(&server, OLD);
        assert_eq!(
            completed(case, &tasks, stop(version, 0)).await,
            DurableTaskState::Blocked
        );
        assert_eq!(heard(case, &tasks, &task, OLD, "old").await, 0);
        assert_eq!(status(case, &task).await, "blocked");
        // The scripted reads were never asked for.
        drop(server);
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}

// Value: protects=a published task whose Blocked report is rejected unarmed by
// settle never triggers a follow-up GitHub recheck read in announce;
// fails_when=announce assumes any generation+1 Blocked snapshot armed a wait
// without checking snapshot.dependency.active; why_new=§3 added Blocked
// recheck without checking whether settle armed a wait; seam=production report
// settlement over live Postgres and the scripted GitHub fixture.
#[tokio::test]
async fn integration_an_unarmed_blocked_report_does_not_recheck_github() {
    exercise(async |case| {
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
        // Only prepare reads the published head; settle rejects watermark 0 != 1
        // and blocks unarmed, so announce must not send a second GitHub read.
        pending(&server, PUBLISHED);
        let task = id(&version.durable_task_id);
        assert_eq!(
            completed(case, &tasks, stop(version, 0)).await,
            DurableTaskState::Blocked
        );
        let live_waits: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM fleet.tasks \
             WHERE id = $1 AND wait_head IS NOT NULL AND wait_cancelled_at IS NULL",
        )
        .bind(&task)
        .fetch_one(&mut *observer(case).await)
        .await
        .expect("live wait count");
        assert_eq!(live_waits, 0, "rejected blocked report arms no wait");
        server.finish().await;
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}

// Value: protects=a published task that settles Blocked on a head whose checks
// are already settled arms no wait and never triggers a self-wake loop in
// announce -> recheck; fails_when=settle arms a wait on an already-settled
// head or recheck wakes Blocked -> Ready without an unsettled-to-settled edge;
// seam=production publication + Blocked report over live Postgres and GitHub fixture.
#[tokio::test]
async fn integration_a_blocked_publisher_with_settled_checks_arms_no_wait_and_does_not_recheck() {
    for conclusion in ["success", "failure"] {
        exercise(async |case| {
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
            // Only prepare reads the published head; checks are already settled so
            // settle must NOT arm a wait and announce must NOT send a second read.
            settled(&server, PUBLISHED, conclusion);
            let task = id(&version.durable_task_id);
            assert_eq!(
                completed(case, &tasks, stop(version, 1)).await,
                DurableTaskState::Blocked
            );
            assert_eq!(status(case, &task).await, "blocked");
            assert_eq!(generation(case, &task).await, 2);
            let (live_waits, recheck_timers): (i64, i64) = sqlx::query_as(
                "SELECT \
                 (SELECT count(*) FROM fleet.tasks \
                  WHERE id = $1 AND wait_head IS NOT NULL AND wait_cancelled_at IS NULL), \
                 (SELECT count(*) FROM loops.timers \
                  WHERE durable_task_id = $1 AND timer_type = 'wait_recheck' \
                    AND cancelled_at IS NULL AND fired_at IS NULL)",
            )
            .bind(&task)
            .fetch_one(&mut *observer(case).await)
            .await
            .expect("live waits and recheck timers");
            assert_eq!(
                (live_waits, recheck_timers),
                (0, 0),
                "already-settled Blocked publisher ({conclusion}) must arm no wait or recheck timer"
            );
            server.finish().await;
            fixture.model.finish().await.expect("model cleanup");
        })
        .await;
    }
}

/// The open pull request at `head`, its one check already completed with `conclusion`.
fn settled(server: &Server, head: &str, conclusion: &str) {
    let repository = json!({"id":101,"full_name":"example/linkwarden"});
    server.push(
        json!({"fixture_request":{"method":"GET","path":"/repos/example/linkwarden/pulls/101"},
        "response":{"number":101,"state":"open","merged":false,
        "head":{"sha":head,"ref":"repair","repo":repository},
        "base":{"sha":OLD,"ref":"main","repo":repository}}}),
    );
    let runs = json!([{"id":100,"name":"test","app":{"slug":"github-actions"},
        "head_sha":head,"status":"completed","conclusion":conclusion}]);
    server.push(json!({"fixture_request":{"method":"GET",
        "path":format!("/repos/example/linkwarden/commits/{head}/check-runs?filter=latest&per_page=100")},
        "response":{"total_count":1,"check_runs":runs}}));
}

/// Binds the fixture task, publishes it to [`PUBLISHED`] and stops it, the
/// head's checks pending at both reads of its report; and the tasks that did.
async fn published_and_blocked(fixture: &Decisions<'_>, server: &Server) -> (Uuid7, DurableTasks) {
    let case = fixture.case;
    let version = fixture.bind_goal().await;
    // Configured after the binding, which takes the installation onto its target.
    let tasks = github_authority::publisher(fixture, server).await;
    let input = garde::Unvalidated::new(prepared(case, version.clone()).await)
        .validate()
        .expect("bounded publication");
    script(server);
    tasks
        .publish_effect(case.run(), &input)
        .await
        .expect("native publication");
    pending(server, PUBLISHED);
    pending(server, PUBLISHED);
    let task = id(&version.durable_task_id);
    assert_eq!(
        completed(case, &tasks, stop(version, 1)).await,
        DurableTaskState::Blocked
    );
    (task, tasks)
}

/// A stop that names no goal call, covering `effects` confirmed publications.
fn stop(task: DecisionDurableTaskVersion, effects: u64) -> DurableTaskReport {
    DurableTaskReport {
        durable_task: task,
        disposition: DurableTaskDisposition::Blocked,
        decision_call_id: None,
        checkpoint_id: None,
        covered_input_sequence: 0,
        effect_watermark: effects,
    }
}

/// The open pull request at `head`, its one check still running.
fn pending(server: &Server, head: &str) {
    let repository = json!({"id":101,"full_name":"example/linkwarden"});
    server.push(
        json!({"fixture_request":{"method":"GET","path":"/repos/example/linkwarden/pulls/101"},
        "response":{"number":101,"state":"open","merged":false,
        "head":{"sha":head,"ref":"repair","repo":repository},
        "base":{"sha":OLD,"ref":"main","repo":repository}}}),
    );
    let runs = json!([{"id":100,"name":"test","app":{"slug":"github-actions"},
        "head_sha":head,"status":"in_progress","conclusion":null}]);
    server.push(json!({"fixture_request":{"method":"GET",
        "path":format!("/repos/example/linkwarden/commits/{head}/check-runs?filter=latest&per_page=100")},
        "response":{"total_count":1,"check_runs":runs}}));
}

/// Delivers a finished check on `head` of `task`'s pull request, answering
/// how many tasks woke.
async fn heard(
    case: &Case,
    tasks: &DurableTasks,
    task: &Uuid7,
    head: &str,
    delivery: &str,
) -> usize {
    let (repository, installation): (i64, i64) = sqlx::query_as(
        "SELECT (target->>'repository_id')::bigint, (target->>'installation_id')::bigint \
         FROM fleet.tasks WHERE id = $1",
    )
    .bind(task)
    .fetch_one(&mut *observer(case).await)
    .await
    .expect("the task's target");
    tasks
        .wake_on_check(&DurableTaskCheck {
            workspace_id: &case.scope.workspace_id,
            installation_id: u64::try_from(installation).expect("an installation identity"),
            repository_id: u64::try_from(repository).expect("a repository identity"),
            head,
            delivery,
            check: None,
        })
        .await
        .expect("a wake")
}

/// A second task of the fleet, bound from a message of its own.
async fn second_goal(case: &Case) -> Uuid7 {
    let source = case.assigned_source().await;
    let bound = case
        .tasks
        .bind(case.run(), &Case::source_plan(source, "second-goal", 1))
        .await
        .expect("a second goal");
    id(&bound
        .items
        .first()
        .and_then(|item| item.durable_task_id.as_ref())
        .expect("the second goal owns a task")
        .to_string())
}

/// Moves `second` onto `first`'s head, waiting on it.
async fn wait_beside(case: &Case, second: &Uuid7, first: &Uuid7) {
    sqlx::query(
        "UPDATE fleet.tasks t SET target = f.target, status = $3, \
         wait_head = f.target->>'head', \
         wait_state = jsonb_build_object('sequence', 1, 'checks', '[]'::jsonb, 'updated_at', now()::timestamptz(3)), \
         wait_cancelled_at = NULL FROM fleet.tasks f WHERE t.id = $1 AND f.id = $2",
    )
    .bind(second)
    .bind(first)
    .bind(DurableTaskState::Waiting.as_str())
    .execute(&mut *observer(case).await)
    .await
    .expect("the second task waits on the head");
}

/// A wait the running task armed on its head before this run.
async fn arm_earlier_wait(case: &Case, task: &Uuid7) {
    sqlx::query(
        "UPDATE fleet.tasks SET wait_head = $2, \
         wait_state = jsonb_build_object('sequence', 1, 'checks', '[]'::jsonb, 'updated_at', now()::timestamptz(3)), \
         wait_cancelled_at = NULL WHERE id = $1",
    )
    .bind(task)
    .bind(OLD)
    .execute(&mut *observer(case).await)
    .await
    .expect("an earlier wait");
}

async fn status(case: &Case, task: &Uuid7) -> String {
    sqlx::query_scalar("SELECT status FROM fleet.tasks WHERE id = $1")
        .bind(task)
        .fetch_one(&mut *observer(case).await)
        .await
        .expect("the task's status")
}

async fn generation(case: &Case, task: &Uuid7) -> i64 {
    sqlx::query_scalar("SELECT generation FROM fleet.tasks WHERE id = $1")
        .bind(task)
        .fetch_one(&mut *observer(case).await)
        .await
        .expect("the task's generation")
}

async fn observer(case: &Case) -> sqlx::pool::PoolConnection<sqlx::Postgres> {
    case.held
        .fixtures
        .database
        .acquire()
        .await
        .expect("observer")
}
