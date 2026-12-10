//! The billing lifecycle: the conformance suite on both billers, the outage
//! policy, and the usage log's once-per-line charge.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_crypto::entropy::Entropy;
use af_wire::usage::UsageLine;
use afd_billing::biller::conformance::{self, BALANCE};
use afd_billing::biller::{
    Account, Ask, Attribution, Biller, FailOpen, Funds, RecordingBiller, Settlement, WorkKey,
};
use afd_billing::ledger::{LedgerBiller, log_lines};
use afd_billing::price::RatedLine;
use afd_billing::{Nanos, Posture};
use afd_db::test_util::{mint_id, unreachable_db};
use jiff::Timestamp;

use crate::lane::Lane;

/// A line's charge in the usage-log checks.
pub(crate) const LINE: Nanos = Nanos::from_i64(25_000);

pub(crate) fn ledger(lane: &Lane) -> LedgerBiller {
    LedgerBiller::new(lane.pool.clone())
}

/// Logs `settlement` on its own connection and runs the async settler so the
/// wallet and daily rollup reflect the logged events, answering the model
/// spend it newly wrote.
pub(crate) async fn log(lane: &Lane, settlement: &Settlement) -> Nanos {
    let now = Timestamp::now();
    let written = log_lines(
        &mut *lane.pool.acquire().await.expect("the lane answers"),
        &Entropy::new(),
        now,
        settlement,
    )
    .await
    .expect("the work logs its lines");
    afd_billing::settler::settle_all(&lane.pool, now)
        .await
        .expect("the settler drains queued usage events");
    written
}

pub(crate) async fn funded_lane() -> (Lane, Account) {
    let lane = Lane::create().await;
    lane.wallet(BALANCE.as_i64(), None, Timestamp::now()).await;
    let payer = Account {
        tenant: lane.tenant.clone(),
        workspace: lane.workspace.clone(),
    };
    (lane, payer)
}

pub(crate) fn rated(seq: u32) -> RatedLine {
    RatedLine {
        usage: UsageLine {
            kind: af_wire::usage::LineKind::Model,
            seq,
            at: Timestamp::now(),
            input_tokens: 10,
            cached_input_tokens: 0,
            cache_write_tokens: 0,
            cache_write_5m_tokens: 0,
            cache_write_1h_tokens: 0,
            output_tokens: 5,
            runtime_ms: 0,
        },
        price: None,
        charged: LINE,
        unpriced_tokens: 0,
    }
}

pub(crate) fn settlement(
    lane: &Lane,
    payer: &Account,
    work: &WorkKey,
    lines: Vec<RatedLine>,
) -> Settlement {
    Settlement {
        work: work.clone(),
        payer: payer.clone(),
        attribution: Attribution::Fleet {
            fleet: lane.fleet.clone(),
            fleet_name: crate::lane::FLEET_NAME.to_owned(),
            turn_id: mint_id(),
        },
        provider: crate::lane::PROVIDER.to_owned(),
        model: "biller-suite".to_owned(),
        posture: Posture::Platform,
        lines,
    }
}

#[tokio::test]
async fn the_recording_biller_passes_the_conformance_suite() {
    let biller = RecordingBiller::new();
    conformance::every_check(&biller, || {
        let payer = Account {
            tenant: mint_id(),
            workspace: mint_id(),
        };
        biller.fund(&payer.tenant, BALANCE);
        async move { payer }
    })
    .await;
}

#[tokio::test]
async fn test_billing_outage_fails_open() {
    let ask = Ask {
        work: WorkKey::FleetRun(mint_id()),
        payer: Account {
            tenant: mint_id(),
            workspace: mint_id(),
        },
        next: LINE,
    };
    let open = FailOpen::new(LedgerBiller::new(unreachable_db()));
    assert_eq!(
        open.check(&ask).await.expect("an open check answers"),
        Funds::Unconfirmed
    );
}
