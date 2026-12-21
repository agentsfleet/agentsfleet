//! Report result, usage, cursor, thread, and turn settlement commit together.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use afd_fleet::run::{Committed, Reported, Runs};
use jiff::Timestamp;

use crate::report_commit::{
    LEDGER_ROWS_AFTER_SETTLE, RESPONSE_ACCEPTED, RESPONSE_POSTGRES_REFUSES, assert_nothing_landed,
    report, seed_child_turn,
};
use crate::report_seed::{DEEP_POOL, Held, SLICE_NANOS, held, run_fee};
use crate::rows::Row;

#[tokio::test]
async fn test_report_persists_result_with_settlement_atomically() {
    let held = held().await;
    let run_id = &held.issued.run_id;
    let settled_at = held.now;
    let from = held.run_a_slice().await;
    let runs = held.fixtures.runs_with_dead_bus();
    let run = runs
        .load_for_report(run_id, &held.runner)
        .await
        .expect("the run load must reach the datastore")
        .expect("the seeded run belongs to the seeded runner");

    assert_a_refused_result_charges_nothing(&held, &runs, &run, settled_at).await;
    let slice = assert_the_retry_commits_all_four(&held, &runs, &run, settled_at, from).await;
    assert_the_repeat_changes_nothing(&held, &runs, &run, settled_at, slice).await;

    held.fixtures.cleanup().await;
}

async fn assert_a_refused_result_charges_nothing(
    held: &Held,
    runs: &Runs,
    run: &Reported,
    settled_at: Timestamp,
) {
    let run_id = &held.issued.run_id;
    let refused = runs
        .commit_report(report(
            run_id,
            &held.runner,
            run,
            (&held.run_key, &held.pricing),
            RESPONSE_POSTGRES_REFUSES,
            settled_at,
        ))
        .await;
    assert!(
        refused.is_err(),
        "a result Postgres will not store must fail the report, not be logged past"
    );
    assert_nothing_landed(
        held,
        "the settle is the FIRST statement in that transaction and it rolled back with the rest",
    )
    .await;
    assert_eq!(
        held.fixtures.text(Row::Run(run_id), "status").await,
        Some(afd_state::sql::RUN_STATUS_ACTIVE.to_owned()),
        "the run stays active, which is what makes the runner's retry possible at all"
    );
}

async fn assert_the_retry_commits_all_four(
    held: &Held,
    runs: &Runs,
    run: &Reported,
    settled_at: Timestamp,
    from: Timestamp,
) -> i64 {
    let run_id = &held.issued.run_id;
    let committed = runs
        .commit_report(report(
            run_id,
            &held.runner,
            run,
            (&held.run_key, &held.pricing),
            RESPONSE_ACCEPTED,
            settled_at,
        ))
        .await
        .expect("the retry must reach the datastore");
    let Committed::Settled {
        charged,
        closed,
        owed,
        ..
    } = committed
    else {
        unreachable!("the only holder of this fleet cannot be fenced out of its own retry")
    };
    let slice = run_fee(held.metered_from(from).await);
    assert!(
        slice >= SLICE_NANOS,
        "the aged meter charges at least a slice: {slice}"
    );
    assert_eq!(
        charged.as_i64(),
        slice,
        "the retry logs the slice ONCE — the refused attempt logged nothing"
    );
    assert!(
        owed.is_none(),
        "this run's event reached the stream without a turn, so it names no \
         destination and nothing is owed; the report-owes-destination suite proves the \
         owed branch"
    );
    let closed = closed.expect(
        "the terminal write closed a row, and the frame announcing it rides that row rather \
         than a second read taken after the commit",
    );
    assert_closing_carries_the_counters(held, &closed).await;
    assert_all_four_landed(held, slice).await;
    slice
}

async fn assert_closing_carries_the_counters(held: &Held, closed: &afd_turns::view::Closed) {
    let stored = afd_turns::view::fleet_counters(&held.fixtures.database, &held.fleet)
        .await
        .expect("the counters read back");
    assert_ne!(
        stored.events_processed, stored.budget_used_nanos,
        "the two counters must differ for a swap to be visible"
    );
    assert_eq!(
        closed.counters, stored,
        "the closing's counters are the database's"
    );
}

async fn assert_the_repeat_changes_nothing(
    held: &Held,
    runs: &Runs,
    run: &Reported,
    settled_at: Timestamp,
    slice: i64,
) {
    let repeated = runs
        .commit_report(report(
            &held.issued.run_id,
            &held.runner,
            run,
            (&held.run_key, &held.pricing),
            RESPONSE_ACCEPTED,
            settled_at,
        ))
        .await
        .expect("a repeated report is an answer, not a fault");
    assert!(
        matches!(repeated, Committed::AlreadySettled),
        "this runner settled this run, so the repeat is told so — a superseded holder is \
         the other empty assignment, and collapsing the two refuses a finished run forever"
    );
    assert_all_four_landed(held, slice).await;
}

#[tokio::test]
async fn test_a_report_over_an_ended_event_keeps_the_stored_result() {
    let held = held().await;
    let run_id = &held.issued.run_id;
    let settled_at = held.now;
    let from = held.run_a_slice().await;
    let runs = held.fixtures.runs_with_dead_bus();
    let run = runs
        .load_for_report(run_id, &held.runner)
        .await
        .expect("the run load must reach the datastore")
        .expect("the seeded run belongs to the seeded runner");

    held.fixtures
        .end_event(&held.fleet, &held.turn_id, af_core::turn::status::PROCESSED)
        .await;

    let committed = runs
        .commit_report(report(
            run_id,
            &held.runner,
            &run,
            (&held.run_key, &held.pricing),
            RESPONSE_ACCEPTED,
            settled_at,
        ))
        .await
        .expect("the report must reach the datastore");
    let Committed::Settled {
        charged,
        closed,
        owed,
        ..
    } = committed
    else {
        unreachable!("the run is this runner's and still active, so the assignment wins")
    };
    assert_eq!(
        charged.as_i64(),
        run_fee(held.metered_from(from).await),
        "the run happened and its usage is logged, whatever the event row already said"
    );
    assert!(
        closed.is_none(),
        "there is no NEW ending to announce, so no completion frame is published for one"
    );
    assert!(
        owed.is_none(),
        "charged does not imply owed: an answer is owed only where its question came \
         from, and this event names no destination"
    );
    assert_eq!(
        held.fixtures
            .text(Row::Event(&held.fleet, &held.turn_id), "answer_text")
            .await,
        None,
        "and the earlier delivery's row is left exactly as it was — a terminal row is \
         never reopened by a later report"
    );
    assert_eq!(
        held.fixtures.text(Row::Run(run_id), "status").await,
        Some(afd_state::sql::RUN_STATUS_REPORTED.to_owned()),
        "the run is terminal, because the settle committed with the rest"
    );

    held.fixtures.cleanup().await;
}

async fn assert_all_four_landed(held: &Held, slice: i64) {
    let settled: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM loops.done_turns WHERE id = $1)")
            .bind(&held.turn_id)
            .fetch_one(&mut *held.fixtures.database.acquire().await.expect("database"))
            .await
            .expect("turn settlement");
    assert!(settled, "the successful report settles its queue row");

    let run_id = &held.issued.run_id;
    assert_eq!(
        held.fixtures.balance(&held.tenant).await,
        Some(DEEP_POOL - slice),
        "the report's transaction logs the slice and debits it in the same commit, once \
         however many times the report is sent"
    );
    assert_eq!(
        held.fixtures.ledger_rows(&held.turn_id).await,
        LEDGER_ROWS_AFTER_SETTLE,
        "one usage line for the final slice, however many times the report is sent"
    );
    assert_eq!(
        held.fixtures
            .text(Row::RuntimeLine(&held.turn_id), "charged_nanos")
            .await,
        Some(slice.to_string()),
        "the line is priced at the slice it measured"
    );
    assert_eq!(
        held.fixtures.text(Row::Run(run_id), "status").await,
        Some(afd_state::sql::RUN_STATUS_REPORTED.to_owned()),
        "the run is terminal"
    );
    assert_eq!(
        held.fixtures
            .text(Row::Event(&held.fleet, &held.turn_id), "status")
            .await,
        Some(af_core::turn::status::PROCESSED.to_owned()),
        "the run's RESULT is durable beside the charge for it — the pairing this dimension \
         exists for"
    );
    assert_eq!(
        held.fixtures
            .text(Row::Event(&held.fleet, &held.turn_id), "answer_text")
            .await,
        Some(RESPONSE_ACCEPTED.to_owned()),
        "and it is the answer the accepted report carried"
    );
    assert!(
        held.fixtures.thread_is_free(&held.fleet).await,
        "the thread is free, and freed in the same commit — a fresh run can no longer race a \
         half-written finalize because there is no half-written state to race"
    );
}

#[tokio::test]
async fn test_waiting_report_returns_continued_by_turn_id_and_ignores_folded_chat() {
    let held = held().await;
    let continuation_id = afd_db::test_util::mint_id();
    seed_child_turn(
        &held,
        &afd_db::test_util::mint_id(),
        af_wire::turn::TurnKind::Chat,
        "steer:api",
    )
    .await
    .expect("folded chat child inserts");
    seed_child_turn(
        &held,
        &continuation_id,
        af_wire::turn::TurnKind::Continuation,
        "continuation:test",
    )
    .await
    .expect("continuation child inserts");

    let runs = held.fixtures.runs_with_dead_bus();
    let run = runs
        .load_for_report(&held.issued.run_id, &held.runner)
        .await
        .expect("run loads")
        .expect("seeded run exists");
    let mut waiting = report(
        &held.issued.run_id,
        &held.runner,
        &run,
        (&held.run_key, &held.pricing),
        RESPONSE_ACCEPTED,
        held.now,
    );
    waiting.outcome.verdict = afd_fleet::run::Verdict::Waiting;
    let committed = runs
        .commit_report(waiting)
        .await
        .expect("waiting report commits");
    let continued = match committed {
        Committed::Settled { closed, .. } => closed.and_then(|c| c.continued_by_turn_id),
        other => {
            assert_eq!(format!("{other:?}"), "Committed::Settled");
            None
        }
    };
    assert_eq!(
        continued,
        Some(continuation_id),
        "commit_report must project the earliest continuation turn while ignoring folded chat turns"
    );
    held.fixtures.cleanup().await;
}
