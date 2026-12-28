//! Exact-head mutation through the real native allocation, issue and receipt path.
use super::{
    super::fixture::{Case, exercise, id},
    fixture::Decisions,
    github_authority,
    publication_refusal::{endpoint, prepared},
};
use af_core::id::Uuid7;
use af_wire::durable_task::DurableTaskEffectState;
use afd_fleet::durable_task::DurableTaskLifecycle as _;
use afd_fleet::test_util::github::Server;
use serde_json::{Value, json};

#[tokio::test]
async fn exact_tested_tree_issues_one_mutation_and_retains_attributable_receipt() {
    exercise(publish).await;
}

async fn publish(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let server = Server::start(vec![]).await;
    let tasks = github_authority::publisher(&fixture, &server).await;
    let input = garde::Unvalidated::new(prepared(case, task).await)
        .validate()
        .expect("bounded publication");
    script(&server);
    let (receipt, replayed) = tasks
        .publish_effect(case.run(), &input)
        .await
        .expect("native publication");
    assert!(!replayed);
    assert_eq!(receipt.state, DurableTaskEffectState::Confirmed);
    assert_eq!(receipt.commit, Some("3".repeat(40)));
    let (again, replayed) = tasks
        .publish_effect(case.run(), &input)
        .await
        .expect("same effect replay");
    assert!(replayed);
    assert_eq!(again, receipt);
    counts(case, &id(&input.durable_task.durable_task_id)).await;
    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
}

/// Runs fresh and replayed `publish_effect` inside `pg_stat_statements` windows
/// against an isolated counted database and returns `(fresh_sql, fresh_acquires,
/// replay_sql, replay_acquires)`.
pub(in crate::test_integration_durable_tasks) async fn measure_publish_effect_cost(
    case: &Case,
    owner: &afd_db::Db,
) -> (
    afd_db::test_util::statements::Ran,
    u64,
    afd_db::test_util::statements::Ran,
    u64,
) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let server = Server::start(vec![]).await;
    let tasks = github_authority::publisher(&fixture, &server).await;
    let input = garde::Unvalidated::new(prepared(case, task).await)
        .validate()
        .expect("bounded publication");
    script(&server);

    let pool = &case.held.fixtures.database;
    let acq_before = pool.acquires();
    let window = afd_db::test_util::statements::Window::open(owner).await;
    let (receipt, replayed) = tasks
        .publish_effect(case.run(), &input)
        .await
        .expect("native publication");
    let fresh_ran = window.close().await;
    let fresh_acquires = pool.acquires() - acq_before;
    assert!(!replayed);
    assert_eq!(receipt.ordinal, 1);
    assert_eq!(receipt.state, DurableTaskEffectState::Confirmed);
    assert_eq!(receipt.commit, Some("3".repeat(40)));

    let acq_before = pool.acquires();
    let window = afd_db::test_util::statements::Window::open(owner).await;
    let (again, replayed) = tasks
        .publish_effect(case.run(), &input)
        .await
        .expect("same effect replay");
    let replay_ran = window.close().await;
    let replay_acquires = pool.acquires() - acq_before;
    assert!(replayed);
    assert_eq!(again, receipt);

    counts(case, &id(&input.durable_task.durable_task_id)).await;
    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
    (fresh_ran, fresh_acquires, replay_ran, replay_acquires)
}

// Value: protects=a write of a large change may take its whole time while the
// runner renews its heartbeat; fails_when=the write ends at the heartbeat's
// last instant and its result is unknown; seam=the heartbeat's own columns,
// about to pass as the write starts, and a GitHub answer later than that.
#[tokio::test]
async fn integration_a_write_outlasts_the_heartbeat_it_started_under() {
    exercise(slow_write).await;
}

async fn slow_write(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let server = Server::start(vec![]).await;
    let tasks = github_authority::publisher(&fixture, &server).await;
    let input = garde::Unvalidated::new(prepared(case, task).await)
        .validate()
        .expect("bounded publication");
    script(&server);
    let (database, run) = (
        case.held.fixtures.database.clone(),
        case.run().run_id.clone(),
    );
    server.observe_requests(move |method, path| {
        let (database, run) = (database.clone(), run.clone());
        async move {
            let writes = path == "/graphql";
            if method != "POST" || !(writes || path.ends_with("/git/trees")) {
                return;
            }
            let left = if writes { 60.0 } else { 1.0 };
            let renew = "WITH beat AS (UPDATE loops.runs SET run_expires_at = \
                clock_timestamp() + make_interval(secs => $2) WHERE id = $1 \
                RETURNING thread_id, run_expires_at) UPDATE loops.threads t \
                SET run_expires_at = beat.run_expires_at FROM beat WHERE t.id = beat.thread_id";
            sqlx::query(renew)
                .bind(&run)
                .bind(left)
                .execute(&mut *database.acquire().await.expect("heartbeat"))
                .await
                .expect("the heartbeat's next instant");
            if writes {
                tokio::time::sleep(std::time::Duration::from_millis(1_500)).await;
            }
        }
    });

    let (receipt, _replayed) = tasks
        .publish_effect(case.run(), &input)
        .await
        .expect("native publication");

    assert_eq!(receipt.state, DurableTaskEffectState::Confirmed);
    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
}

async fn counts(case: &Case, task: &Uuid7) {
    let row: (i32, i64, String) = sqlx::query_as(
        "SELECT used_commits,confirmed_commit_sequence,target->>'head' FROM fleet.tasks t WHERE id=$1",
    )
    .bind(task)
    .fetch_one(
        &mut *case
            .held
            .fixtures
            .database
            .acquire()
            .await
            .expect("observer"),
    )
    .await
    .expect("native receipt counters");
    assert_eq!(row, (1, 1, "3".repeat(40)));
}

fn push(server: &Server, method: &str, path: &str, response: &Value) {
    server.push(json!({"fixture_request":{"method":method,"path":format!("/repos/example/linkwarden/{path}")},"response":response}));
}

pub(super) fn script(server: &Server) {
    preparation(server);
    server.push(json!({"fixture_request":{"method":"POST","path":"/graphql","publication":true},
        "response":{"data":{"createCommitOnBranch":{"commit":{"oid":"3".repeat(40),"tree":{"oid":"2".repeat(40)},"parents":{"nodes":[{"oid":"0".repeat(40)}]}}}}}}));
}

pub(super) fn preparation(server: &Server) {
    push(
        server,
        "GET",
        "pulls/101",
        &json!({"number":101,"state":"open","merged":false,"head":endpoint("repair"),"base":endpoint("main")}),
    );
    push(
        server,
        "GET",
        "branches/repair",
        &json!({"protected":false,"commit":{"sha":"0".repeat(40)}}),
    );
    push(
        server,
        "GET",
        &format!("git/commits/{}", "0".repeat(40)),
        &json!({"sha":"0".repeat(40),"tree":{"sha":"1".repeat(40)}}),
    );
    push(
        server,
        "GET",
        &format!("git/trees/{}", "1".repeat(40)),
        &json!({"tree":[],"truncated":false}),
    );
    objects(server);
}

fn objects(server: &Server) {
    server.push(json!({"fixture_request":{"method":"POST","path":"/repos/example/linkwarden/git/trees",
        "body":{"base_tree":"1".repeat(40),"tree":[{"path":"README.md","mode":"100644","type":"blob","content":"fix"}]}},"response":{"sha":"2".repeat(40)}}));
}
