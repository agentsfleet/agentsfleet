//! Low-balance contention and fail-closed hold reservation proofs.

use std::sync::Arc;

use af_core::clock;
use af_crypto::entropy::Entropy;
use af_wire::usage::LineKind;
use afd_billing::biller::{Biller as _, Funds, ReserveAsk, WorkKey};
use afd_billing::{Nanos, Posture, TrancheBiller, TrancheConfig, settler};
use afd_db::test_util::{mint_id, unreachable_db};
use tokio::sync::Barrier;
use tokio::task::JoinSet;

use crate::fixture::{Scene, log_event, rated_line};

const CALLERS: usize = 100;
const ONE_CENT_NANOS: i64 = 10_000_000;
const FLOOR_NANOS: i64 = 1_000_000;

/// 100 barrier-synchronized assignments racing a $0.01 wallet admit at most one
/// bounded hold (<= $0.01), reject all excess callers with zero overdraft, keep
/// self-managed runs off the hold path, and fail closed on database outage.
#[tokio::test(flavor = "multi_thread")]
async fn integration_low_balance_hundred_parallel_assignments_zero_overdraft() {
    let _serial = crate::fixture::serial_guard().await;
    let scene = Scene::create(ONE_CENT_NANOS, "24").await;
    let biller = Arc::new(scene.replica(TrancheConfig::default()));
    let barrier = Arc::new(Barrier::new(CALLERS));
    let mut set = JoinSet::new();

    for _ in 0..CALLERS {
        let biller = Arc::clone(&biller);
        let barrier = Arc::clone(&barrier);
        let payer = scene.payer();
        set.spawn(async move {
            let attempt = mint_id();
            barrier.wait().await;
            let ask = ReserveAsk {
                work: WorkKey::FleetRun(attempt.clone()),
                payer,
                floor: Nanos::from_i64(FLOOR_NANOS),
                posture: Posture::Platform,
            };
            let result = biller.reserve(&ask).await.expect("reserve answers");
            (attempt, result)
        });
    }

    let mut admitted = Vec::new();
    let mut rejected = 0_usize;
    let mut unconfirmed = 0_usize;
    while let Some(joined) = set.join_next().await {
        let (attempt, verdict) = joined.expect("task finishes");
        match verdict {
            Funds::Covered => admitted.push(attempt),
            Funds::Short { .. } => rejected += 1,
            Funds::Unconfirmed => unconfirmed += 1,
        }
    }
    assert_eq!(unconfirmed, 0, "reserve must never return Unconfirmed");

    assert_eq!(admitted.len(), 1, "at most one bounded hold may succeed");
    assert_eq!(
        rejected,
        CALLERS - 1,
        "99 excess assigners settle exhausted"
    );

    let (balance, reserved) = scene.wallet_state().await;
    assert_eq!(balance, ONE_CENT_NANOS);
    assert!(reserved > 0 && reserved <= ONE_CENT_NANOS);
    assert!(balance - reserved >= 0, "zero overdraft on reserved_nanos");

    let winner = admitted.first().expect("one admitted winner");
    verify_hold_settlement_and_postures(&scene, biller.as_ref(), winner).await;
    scene.close().await;
}

async fn verify_own_hold_deduct_headroom(
    scene: &Scene,
    biller: &TrancheBiller,
    winner: &af_core::id::Uuid7,
    spent: i64,
) {
    // Before any usage event is logged, the winner's own unreleased hold covers
    // its headroom even though `available_before == 0`.
    assert_eq!(
        biller
            .deduct(
                &scene.payer(),
                Some(winner),
                Nanos::from_i64(0),
                Nanos::from_i64(FLOOR_NANOS),
            )
            .await
            .expect("winner initial deduct answers"),
        Funds::Covered,
        "freshly admitted attempt can spend its own hold before first usage event"
    );
    log_event(
        scene,
        winner,
        Posture::Platform,
        vec![rated_line(LineKind::Runtime, 0, spent, clock::now())],
    )
    .await;
    // The winner reserved the entire $0.01 balance (`available_before == 0`), so
    // its own mid-run `deduct` must spend its remaining $0.005 hold while a
    // sibling attempt without a hold sees zero available balance.
    assert_eq!(
        biller
            .deduct(
                &scene.payer(),
                Some(winner),
                Nanos::from_i64(spent),
                Nanos::from_i64(FLOOR_NANOS),
            )
            .await
            .expect("winner mid-run deduct answers"),
        Funds::Covered,
        "running attempt can spend its own remaining hold"
    );
    let sibling = mint_id();
    assert!(
        matches!(
            biller
                .deduct(
                    &scene.payer(),
                    Some(&sibling),
                    Nanos::from_i64(0),
                    Nanos::from_i64(FLOOR_NANOS),
                )
                .await
                .expect("sibling deduct answers"),
            Funds::Short { .. }
        ),
        "sibling attempt must not spend another attempt's hold"
    );
    // Once the winner's next-call headroom exceeds its remaining hold ($0.005),
    // deduct must refuse cleanly.
    assert!(
        matches!(
            biller
                .deduct(
                    &scene.payer(),
                    Some(winner),
                    Nanos::from_i64(spent),
                    Nanos::from_i64(ONE_CENT_NANOS),
                )
                .await
                .expect("oversized headroom deduct answers"),
            Funds::Short { .. }
        ),
        "headroom exceeding remaining own hold must return Funds::Short"
    );
}

async fn verify_hold_settlement_and_postures(
    scene: &Scene,
    biller: &TrancheBiller,
    winner: &af_core::id::Uuid7,
) {
    let spent = 5_000_000_i64;
    verify_own_hold_deduct_headroom(scene, biller, winner, spent).await;
    // A `$0` final report (`has_usage = false`) must NOT release the hold while
    // earlier mid-run usage for the same attempt is still queued for settlement.
    biller
        .mark_attempt_settled(winner, false)
        .await
        .expect("immediate release respects pending queued usage");
    assert!(
        scene.wallet_state().await.1 > 0,
        "hold stays reserved while usage events are queued in usage_settlement_queue"
    );
    // Settle the mid-run $0.005 event while the attempt is still active
    // (`settle_ready = false`). The wallet balance drops to $0.005 while the
    // $0.01 hold remains reserved (`available = -$0.005`); a single-snapshot
    // deduct must still see $0.005 remaining — never $0.01.
    settler::settle_all(&scene.db, clock::now())
        .await
        .expect("settler drains mid-run event while keeping active hold");
    assert_eq!(
        scene.wallet_state().await,
        (ONE_CENT_NANOS - spent, ONE_CENT_NANOS),
        "wallet debited $0.005 while active hold stays reserved"
    );
    assert_eq!(
        biller
            .deduct(
                &scene.payer(),
                Some(winner),
                Nanos::from_i64(0),
                Nanos::from_i64(FLOOR_NANOS),
            )
            .await
            .expect("post-settlement winner deduct answers"),
        Funds::Covered,
        "post-settlement snapshot still covers remaining $0.005"
    );
    assert_eq!(
        biller
            .deduct(
                &scene.payer(),
                Some(winner),
                Nanos::from_i64(0),
                Nanos::from_i64(ONE_CENT_NANOS),
            )
            .await
            .expect("post-settlement oversized deduct answers"),
        Funds::Short {
            available: Nanos::from_i64(ONE_CENT_NANOS - spent),
            asked: Nanos::from_i64(ONE_CENT_NANOS),
        },
        "settled spend must never reappear as available credit"
    );
    biller
        .mark_attempt_settled(winner, true)
        .await
        .expect("mark winner hold settle_ready");
    settler::settle_all(&scene.db, clock::now())
        .await
        .expect("settler drains winner usage and hold");
    assert_eq!(
        scene.wallet_state().await,
        (ONE_CENT_NANOS - spent, 0),
        "settled attempt debits exact spend and releases its hold"
    );

    verify_byok_and_db_outage(scene, biller).await;
}

async fn verify_byok_and_db_outage(scene: &Scene, biller: &TrancheBiller) {
    // Self-managed (BYOK) skips holds/tranches while still logging zero-rated usage.
    let byok_attempt = mint_id();
    let byok = biller
        .reserve(&ReserveAsk {
            work: WorkKey::FleetRun(byok_attempt.clone()),
            payer: scene.payer(),
            floor: Nanos::from_i64(FLOOR_NANOS),
            posture: Posture::SelfManaged,
        })
        .await
        .expect("self-managed reserve answers");
    assert_eq!(byok, Funds::Covered);
    assert_eq!(scene.wallet_state().await.1, 0, "BYOK reserves nothing");
    log_event(
        scene,
        &byok_attempt,
        Posture::SelfManaged,
        vec![rated_line(LineKind::Model, 0, 0, clock::now())],
    )
    .await;

    // Database outage fails closed on new reservations.
    let dead = TrancheBiller::new(
        unreachable_db(),
        mint_id(),
        TrancheConfig::default(),
        Entropy::new(),
    );
    let outage = dead
        .reserve(&ReserveAsk {
            work: WorkKey::FleetRun(mint_id()),
            payer: scene.payer(),
            floor: Nanos::from_i64(FLOOR_NANOS),
            posture: Posture::Platform,
        })
        .await;
    assert!(outage.is_err(), "DB outage must fail closed on reserve");
}
