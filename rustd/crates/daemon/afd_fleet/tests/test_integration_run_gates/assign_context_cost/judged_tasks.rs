//! Judged chat `unfinished_tasks` query-folding cost and parity proofs.

use af_core::id::Uuid7;
use af_wire::durable_task::{DurableTaskCandidatePullRequest, DurableTaskCheck, DurableTaskState};
use af_wire::run::TaggedRun;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{self, Ran, Window};

use super::super::chat::Chat;
use super::super::decision;
use super::judged_seed::{JUDGED_COMMIT, enable_judged_runner, seed_judged_tasks};
use super::seed_follow_up_turn;
use crate::report_seed::SLICE;
use crate::support::Fixtures;

fn assert_judged_unfinished_tasks(
    answer: &serde_json::Value,
    follow_up_id: &Uuid7,
    older_pr_task: &Uuid7,
    newer_api_task: &Uuid7,
) {
    let body = answer.to_string();
    let TaggedRun::Fleet(run) =
        serde_json::from_str::<TaggedRun<'_>>(&body).expect("fleet payload");
    assert_eq!(run.event.turn_id.as_ref(), follow_up_id.as_str());
    assert!(run.decision.is_some(), "judged run carries decision");
    assert_eq!(
        run.unfinished_tasks.len(),
        2,
        "terminal task excluded, both unfinished tasks loaded"
    );
    let first = run.unfinished_tasks.first().expect("newest unfinished");
    assert_eq!(first.durable_task_id, newer_api_task.as_str());
    assert_eq!(first.title, "triage-worker");
    assert_eq!(first.state, DurableTaskState::Running);
    assert_eq!(first.last_answer.as_deref(), Some("Checked 4 open alerts."));
    let second = run.unfinished_tasks.get(1).expect("older unfinished");
    assert_eq!(second.durable_task_id, older_pr_task.as_str());
    assert_eq!(second.title, "lint-fixer");
    assert_eq!(second.state, DurableTaskState::Blocked);
    assert_eq!(second.generation, 2);
    assert_eq!(
        second.pull_request,
        Some(DurableTaskCandidatePullRequest {
            repository: "acme/shop".to_owned(),
            number: 88,
            url: "https://github.com/acme/shop/pull/88".to_owned(),
        })
    );
    assert_eq!(second.last_commit.as_deref(), Some(JUDGED_COMMIT));
    assert_eq!(
        second.checks,
        vec![DurableTaskCheck {
            id: 9,
            name: "ci/lint".to_owned(),
            app: "github-actions".to_owned(),
            status: "completed".to_owned(),
            conclusion: Some("failure".to_owned()),
        }]
    );
    assert_eq!(second.last_answer.as_deref(), Some("ci/lint failed"));
}

fn assert_judged_query_budget(acquires: u64, ran: &Ran) {
    // Judged chat `assign_selected` uses 7 checkouts and 10 SQL (9 base + 1 decision
    // revision lookup; `unfinished_tasks` folds into `assignment_context.sql`).
    assert_eq!(
        acquires,
        7,
        "judged assign_selected should use 7 pool checkouts (total_sql={}): {:?}",
        ran.total(),
        ran.statements()
    );
    assert_eq!(ran.total(), 10, "{:?}", ran.statements());
    assert_eq!(
        ran.calls_containing("unfinished_tasks AS ("),
        1,
        "folded assignment_context with unfinished_tasks runs once: {:?}",
        ran.statements()
    );
    assert_eq!(
        ran.calls_containing("SELECT t.id, t.title, t.status AS state"),
        0,
        "standalone input_candidates.sql must not execute on judged chat run: {:?}",
        ran.statements()
    );
}

/// On a judged chat run, `unfinished_tasks` folds into `assignment_context.sql`
/// (10 SQL = 9 base + 1 decision revision + 0 standalone `input_candidates` queries)
/// while preserving exact `created_at DESC, id DESC` order and full field parity.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_judged_chat_run_folds_unfinished_tasks_into_assignment_context() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let chat = Chat::open_in(fixtures).await;
    let model = enable_judged_runner(&chat).await;
    let (older_pr_task, newer_api_task) = seed_judged_tasks(&chat).await;

    let (follow_up_id, assigned) = seed_follow_up_turn(&chat).await;
    assert!(
        assigned.opened.judged,
        "test requires a judged chat assignment"
    );

    let plane = chat.fixtures.plane();
    let acquires_before = chat.fixtures.database.acquires();
    let window = Window::open(&owner).await;
    let answer = plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 2))
        .await
        .expect("judged follow-up run issues")
        .expect("assigned payload");
    let ran = window.close().await;
    let acquires = chat.fixtures.database.acquires() - acquires_before;

    assert_judged_unfinished_tasks(&answer, &follow_up_id, &older_pr_task, &newer_api_task);
    assert_judged_query_budget(acquires, &ran);

    decision::select(&chat.fixtures, &chat.runner, None).await;
    model.finish().await.expect("cleanup decision model");
    owner.close().await;
    chat.fixtures.cleanup().await;
}
