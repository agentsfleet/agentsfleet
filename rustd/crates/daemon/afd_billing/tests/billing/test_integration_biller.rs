//! The ledger biller against live Postgres: the conformance suite, what a
//! logged line leaves for the next check, and the once-per-line debit.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_crypto::entropy::Entropy;
use af_wire::usage::{LineKind, UsageLine};
use afd_billing::Nanos;
use afd_billing::biller::conformance::{self, BALANCE};
use afd_billing::biller::{Account, Ask, Biller, FailOpen, Funds, RecordingBiller, WorkKey};
use afd_billing::ledger::{LedgerBiller, LoggedLines, log_lines_with_max_seq};
use afd_billing::price::RatedLine;
use afd_db::test_util::{mint_id, unreachable_db};
use jiff::Timestamp;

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
    let rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM billing.usage_events WHERE run_id = $1")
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

#[derive(Debug)]
struct UnreachableCheckBiller(LedgerBiller);

#[async_trait::async_trait]
impl Biller for UnreachableCheckBiller {
    async fn check(&self, ask: &Ask) -> afd_billing::Result<Funds> {
        self.0.check(ask).await
    }

    async fn balance(&self, payer: &Account) -> afd_billing::Result<afd_billing::biller::Balance> {
        self.0.balance(payer).await
    }
}

fn runtime_rated(at: Timestamp) -> RatedLine {
    RatedLine {
        usage: UsageLine {
            kind: LineKind::Runtime,
            seq: 0,
            at,
            input_tokens: 0,
            cached_input_tokens: 0,
            cache_write_tokens: 0,
            cache_write_5m_tokens: 0,
            cache_write_1h_tokens: 0,
            output_tokens: 0,
            runtime_ms: 1_000,
        },
        price: None,
        charged: LINE,
        unpriced_tokens: 0,
    }
}

#[tokio::test]
async fn test_log_lines_with_max_seq_tracks_fresh_replay_out_of_order_runtime_and_empty() {
    let (lane, payer) = funded_lane().await;
    let entropy = Entropy::new();
    let now = Timestamp::now();
    let work = WorkKey::FleetRun(mint_id());
    let mut conn = lane.pool.acquire().await.expect("the lane answers");

    let cases: [(&str, Vec<RatedLine>, Nanos, Option<u32>); 5] = [
        ("first seq 0", vec![rated(0)], LINE, Some(0)),
        ("replay seq 0", vec![rated(0)], Nanos::ZERO, Some(0)),
        ("advance to seq 3", vec![rated(0), rated(3)], LINE, Some(3)),
        ("out-of-order seq 2", vec![rated(2)], LINE, Some(3)),
        ("empty settlement", vec![], Nanos::ZERO, Some(3)),
    ];
    for (label, lines, expected_nanos, expected_seq) in cases {
        let logged = log_lines_with_max_seq(
            &mut *conn,
            &entropy,
            now,
            &settlement(&lane, &payer, &work, lines),
        )
        .await
        .expect(label);
        assert_eq!(
            logged,
            LoggedLines {
                model_nanos: expected_nanos,
                max_model_seq: expected_seq,
            },
            "{label}"
        );
    }

    let runtime_work = WorkKey::FleetRun(mint_id());
    let runtime_only = log_lines_with_max_seq(
        &mut *conn,
        &entropy,
        now,
        &settlement(&lane, &payer, &runtime_work, vec![runtime_rated(now)]),
    )
    .await
    .expect("runtime-only insert");
    assert_eq!(
        runtime_only,
        LoggedLines {
            model_nanos: Nanos::ZERO,
            max_model_seq: None,
        }
    );
}

#[tokio::test]
async fn test_biller_uses_pool_and_check_on_across_ledger_fail_open_and_recording() {
    let (lane, payer) = funded_lane().await;
    let other_pool = unreachable_db();
    let ledger_biller = ledger(&lane);
    let fail_open_ledger = FailOpen::new(ledger_biller.clone());
    let recording = RecordingBiller::new();
    recording.fund(&payer.tenant, BALANCE);
    let fail_open_recording = FailOpen::new(RecordingBiller::new());

    assert!(ledger_biller.uses_pool(&lane.pool));
    assert!(!ledger_biller.uses_pool(&other_pool));
    assert!(fail_open_ledger.uses_pool(&lane.pool));
    assert!(!fail_open_ledger.uses_pool(&other_pool));
    assert!(!recording.uses_pool(&lane.pool));
    assert!(!fail_open_recording.uses_pool(&lane.pool));

    let ask_covered = Ask {
        work: WorkKey::FleetRun(mint_id()),
        payer: payer.clone(),
        next: BALANCE,
    };
    let ask_short = Ask {
        work: WorkKey::FleetRun(mint_id()),
        payer: payer.clone(),
        next: Nanos::from_i64(BALANCE.as_i64() + 1),
    };
    let ask_missing = Ask {
        work: WorkKey::FleetRun(mint_id()),
        payer: Account {
            tenant: mint_id(),
            workspace: mint_id(),
        },
        next: LINE,
    };

    let mut conn = lane.pool.acquire().await.expect("connection");
    let acquires_before = lane.pool.acquires();
    assert_eq!(
        ledger_biller
            .check_on(&mut conn, &ask_covered)
            .await
            .expect("covered"),
        Funds::Covered
    );
    assert_eq!(
        ledger_biller
            .check_on(&mut conn, &ask_short)
            .await
            .expect("short"),
        Funds::Short {
            available: BALANCE,
            asked: ask_short.next,
        }
    );
    assert!(
        ledger_biller
            .check_on(&mut conn, &ask_missing)
            .await
            .expect_err("missing wallet")
            .is_wallet_missing()
    );
    assert_eq!(
        fail_open_ledger
            .check_on(&mut conn, &ask_covered)
            .await
            .expect("fail-open covered"),
        Funds::Covered
    );
    assert_eq!(
        recording
            .check_on(&mut conn, &ask_covered)
            .await
            .expect("recording default check_on delegates"),
        Funds::Covered
    );
    assert_eq!(
        lane.pool.acquires() - acquires_before,
        0,
        "check_on must reuse the caller's held connection with 0 extra pool acquires"
    );

    let dead_open = FailOpen::new(LedgerBiller::new(other_pool.clone()));
    assert!(
        dead_open
            .check_on(&mut conn, &ask_missing)
            .await
            .expect_err("missing wallet is not an outage")
            .is_wallet_missing()
    );
    let timeout_open = FailOpen::new(UnreachableCheckBiller(LedgerBiller::new(other_pool)));
    assert_eq!(
        timeout_open
            .check_on(&mut conn, &ask_covered)
            .await
            .expect("unanswered check_on fails open"),
        Funds::Unconfirmed
    );
}
