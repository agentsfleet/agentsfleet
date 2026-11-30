//! The ledger biller against live Postgres: the conformance suite, what a
//! logged line leaves for the next check, and the once-per-line debit.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use afd_billing::Nanos;
use afd_billing::biller::conformance::{self, BALANCE};
use afd_billing::biller::{Ask, Biller, Funds, WorkKey};
use afd_db::test_util::mint_id;

use crate::biller::{LINE, funded_lane, ledger, log, rated, settlement};
use crate::lane::Lane;

#[tokio::test]
async fn test_every_biller_passes_the_conformance_suite() {
    let lane = Lane::create().await;
    let biller = ledger(&lane);
    conformance::every_check(&biller, async || funded_lane().await.1).await;
}

/// A logged line is debited as it is written, so the very next check weighs
/// the balance it left.
#[tokio::test]
async fn test_a_logged_line_counts_against_a_check() {
    let (lane, payer) = funded_lane().await;
    let biller = ledger(&lane);
    let work = WorkKey::FleetRun(mint_id());
    log(&lane, &settlement(&lane, &payer, &work, vec![rated(0)])).await;
    let left = Nanos::from_i64(BALANCE.as_i64() - LINE.as_i64());
    let check = |next: Nanos| {
        let (biller, payer, work) = (biller.clone(), payer.clone(), work.clone());
        async move {
            biller
                .check(&Ask { work, payer, next })
                .await
                .expect("the check answers")
        }
    };
    assert_eq!(
        check(left).await,
        Funds::Covered,
        "what the logged line leaves is covered"
    );
    let past = Nanos::from_i64(left.as_i64() + 1);
    assert_eq!(
        check(past).await,
        Funds::Short {
            available: left,
            asked: past
        },
        "the logged line is already charged"
    );
}

/// A line logged twice is one row and one debit: the second write finds the
/// line under its `(work, kind, seq)` and charges nothing, while a new line in
/// the same write is charged once.
#[tokio::test]
async fn a_logged_line_debits_its_wallet_once() {
    let (lane, payer) = funded_lane().await;
    let biller = ledger(&lane);
    let work = WorkKey::FleetRun(mint_id());
    let first = settlement(&lane, &payer, &work, vec![rated(0)]);
    assert_eq!(log(&lane, &first).await, LINE, "the first write is new");
    assert_eq!(
        log(&lane, &first).await,
        Nanos::ZERO,
        "the repeat writes nothing new"
    );
    let next = settlement(&lane, &payer, &work, vec![rated(0), rated(1)]);
    assert_eq!(log(&lane, &next).await, LINE, "only the new line is new");
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM billing.usage_lines WHERE work_type = $1 AND work_id = $2",
    )
    .bind(work.work_type())
    .bind(work.id())
    .fetch_one(&mut *lane.pool.acquire().await.expect("the lane answers"))
    .await
    .expect("counts lines");
    assert_eq!(rows, 2, "each (work, kind, seq) is one row");
    let balance = biller.balance(&payer).await.expect("balance answers");
    assert_eq!(
        balance.balance.as_i64(),
        BALANCE.as_i64() - LINE.as_i64() * 2,
        "each line is debited once"
    );
}
