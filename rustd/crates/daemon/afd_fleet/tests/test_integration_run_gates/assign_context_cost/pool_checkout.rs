//! Shared pool-checkout and claim/issue query-budget proofs.

use af_core::id::Uuid7;
use af_observability::verb_span::VerbClock;
use af_wire::run::TaggedRun;
use af_wire::turn::TurnKind;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{self, Ran, Window};
use afd_fleet::run::AssignRequest;

use super::super::chat::{ASKED_LATER, Chat, FIRST_ANSWER, FIRST_MESSAGE, FOLLOW_UP, first_turn};
use super::{learned, seed_follow_up_turn};
use crate::report_seed::SLICE;
use crate::support::Fixtures;

fn assert_follow_up_payload(answer: &serde_json::Value, follow_up_id: &Uuid7) {
    let body = answer.to_string();
    let TaggedRun::Fleet(run) =
        serde_json::from_str::<TaggedRun<'_>>(&body).expect("fleet payload");
    assert_eq!(run.event.turn_id.as_ref(), follow_up_id.as_str());
    let history: Vec<(String, String)> = run
        .history
        .into_iter()
        .map(|turn| (turn.message.into_owned(), turn.answer.into_owned()))
        .collect();
    assert_eq!(history, first_turn());
    let mut memory: Vec<(String, String)> = run
        .memory
        .expect("memory window carried")
        .memory
        .into_iter()
        .map(|entry| (entry.key.into_owned(), entry.content.into_owned()))
        .collect();
    memory.sort();
    assert_eq!(
        memory,
        vec![
            (
                "flaky-test".to_owned(),
                "b fails only under load".to_owned()
            ),
            ("owner".to_owned(), "the ci channel".to_owned()),
        ]
    );
}

fn assert_folded_issue_lock_queries(ran: &Ran) {
    let folded_issue_lock_calls: u64 = ran
        .statements()
        .iter()
        .filter(|(sql, _)| {
            sql.contains("identity.lock_workspace")
                && sql.contains("fleet.fleets")
                && sql.contains("runner.runners")
                && sql.contains("FOR UPDATE")
        })
        .map(|(_, calls)| *calls)
        .sum();
    assert_eq!(
        folded_issue_lock_calls,
        1,
        "lock_issue_scope_and_host should execute once: {:?}",
        ran.statements()
    );
    for forbidden_unfolded_lock in [
        "SELECT worker_count, status,",
        "SELECT f.id FROM fleet.fleets f\nJOIN workspace w",
    ] {
        assert!(
            !ran.statements()
                .iter()
                .any(|(sql, _)| sql.contains(forbidden_unfolded_lock)),
            "unfolded issue lock query `{forbidden_unfolded_lock}` must not execute: {:?}",
            ran.statements()
        );
    }
}

fn assert_folded_context_queries(ran: &Ran) {
    let folded_context_calls: u64 = ran
        .statements()
        .iter()
        .filter(|(sql, _)| {
            sql.contains("loops.compactions")
                && sql.contains("loops.done_turns")
                && sql.contains("loops.items")
                && sql.contains("memory.window")
                && sql.contains("share_overlay")
        })
        .map(|(_, calls)| *calls)
        .sum();
    assert_eq!(
        folded_context_calls,
        1,
        "assignment_context should execute once: {:?}",
        ran.statements()
    );
    for forbidden_solo in [
        "SELECT document FROM loops.compactions",
        "FROM memory.window($1, $2, $3)",
        "SELECT (request_json -> 'share_overlay')::text",
        "WITH RECURSIVE lineage AS",
    ] {
        assert!(
            !ran.statements()
                .iter()
                .any(|(sql, _)| sql.contains(forbidden_solo)),
            "unfolded best-effort query `{forbidden_solo}` must not execute: {:?}",
            ran.statements()
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_assign_context_shares_one_pool_checkout_sequentially() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let chat = Chat::open_in(fixtures).await;
    let (follow_up_id, assigned) = seed_follow_up_turn(&chat).await;

    let plane = chat.fixtures.plane();
    let acquires_before = chat.fixtures.database.acquires();
    let window = Window::open(&owner).await;
    let answer = plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 2))
        .await
        .expect("follow-up run issues")
        .expect("assigned payload");
    let ran = window.close().await;
    let acquires = chat.fixtures.database.acquires() - acquires_before;

    assert_follow_up_payload(&answer, &follow_up_id);
    // Single-checkout MVCC folding across context, issue scope+host locks, provider
    // metadata+envelope, and delivery metadata bounds `assign_selected` to 7 checkouts
    // and 9 SQL statements.
    assert_eq!(
        acquires,
        7,
        "assign_selected should reuse shared pool checkouts (total_sql={}): {:?}",
        ran.total(),
        ran.statements()
    );
    assert_eq!(ran.total(), 9, "{:?}", ran.statements());
    assert_folded_issue_lock_queries(&ran);
    assert_folded_context_queries(&ran);

    owner.close().await;
    chat.fixtures.cleanup().await;
}

async fn seed_ready_follow_up_message(chat: &Chat) -> Uuid7 {
    chat.ask(TurnKind::Chat, FIRST_MESSAGE, chat.fixtures.enrolled_at())
        .await;
    let first = chat.run(&chat.runner, chat.fixtures.enrolled_at()).await;
    chat.answer_remembering(
        &chat.runner,
        &first,
        FIRST_ANSWER,
        learned(),
        chat.fixtures.after(SLICE),
    )
    .await;
    chat.ask(TurnKind::Chat, FOLLOW_UP, chat.fixtures.after(ASKED_LATER))
        .await
}

fn assert_ready_assign_budget(acquires: u64, ran: &Ran) {
    // `claim_ready_lane.sql` projects `host_run_version` inline: 1 checkout + 1 SQL for
    // claim plus 7 checkouts + 9 SQL for delivery = 8 checkouts and 10 SQL total.
    assert_eq!(
        acquires,
        8,
        "ready assign_with should use 8 pool checkouts (total_sql={}): {:?}",
        ran.total(),
        ran.statements()
    );
    assert_eq!(ran.total(), 10, "{:?}", ran.statements());
    assert_eq!(
        ran.calls_containing("SELECT run_version FROM runner.runners"),
        0,
        "assignment_ticket pre-query must not run: {:?}",
        ran.statements()
    );
    assert_eq!(
        ran.calls_containing("has_ready AS MATERIALIZED"),
        1,
        "claim_ready_lane must execute once: {:?}",
        ran.statements()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_assign_with_ready_turn_skips_ticket_query() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let chat = Chat::open_in(fixtures).await;
    let follow_up_id = seed_ready_follow_up_message(&chat).await;

    let plane = chat.fixtures.plane();
    let acquires_before = chat.fixtures.database.acquires();
    let window = Window::open(&owner).await;
    let answer = plane
        .assign_with(
            AssignRequest {
                runner: &chat.runner,
                parked: &[],
                degraded: false,
                credits: 1,
                now: chat.fixtures.after(SLICE * 2),
                recovery: None,
            },
            &mut afd_fleet::run::AssignmentPass::new(&mut VerbClock::untimed()),
            |run, _metadata| serde_json::to_value(run).expect("serialize tagged run"),
        )
        .await
        .expect("ready assign_with issues")
        .expect("assigned payload");
    let ran = window.close().await;
    let acquires = chat.fixtures.database.acquires() - acquires_before;

    assert_follow_up_payload(&answer, &follow_up_id);
    assert_ready_assign_budget(acquires, &ran);

    owner.close().await;
    chat.fixtures.cleanup().await;
}

// Value: protects=the gateway can release the exact run when encoding fails;
// fails_when=the attempt is lost with the future, stale or no longer fenced;
// seam=the real issue path, failed encoder and unsent-run release over Postgres.
#[tokio::test]
async fn failed_encoding_leaves_the_issued_attempt_available_for_release() {
    let chat = Chat::open_in(Fixtures::create_isolated().await).await;
    let turn = seed_ready_follow_up_message(&chat).await;
    let plane = chat.fixtures.plane();
    let mut clock = VerbClock::untimed();
    let mut pass = afd_fleet::run::AssignmentPass::new(&mut clock);
    let encoded = plane
        .assign_with(
            AssignRequest {
                runner: &chat.runner,
                parked: &[],
                degraded: false,
                credits: 1,
                now: chat.fixtures.after(SLICE * 2),
                recovery: None,
            },
            &mut pass,
            |_payload, metadata| Err::<(), _>(metadata.run_id),
        )
        .await
        .expect("issue before encoding")
        .expect("selected turn");
    let (run_id, turn_id, fence) = pass.attempt().expect("the caller retains the attempt");
    assert_eq!(encoded, Err(run_id.clone()));
    assert_eq!(turn_id, &turn);
    for expected in [true, false] {
        let released = plane
            .runs
            .release_unsent(run_id, &chat.runner, *fence)
            .await
            .expect("release");
        assert_eq!(released, expected);
    }
    chat.fixtures.cleanup().await;
}
