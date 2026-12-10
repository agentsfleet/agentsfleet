//! Multi-replica credit-tranche scaling, crashed-replica TTL reclamation, and
//! mid-run exhaustion proofs.

use std::sync::Arc;

use af_core::clock;
use af_observability::metrics::declared::billing::BILLING_TRANCHE_REPLENISHMENTS_TOTAL;
use af_observability::metrics::label::billing::{TrancheOutcome, TrancheTier};
use af_observability::semconv;
use af_observability::test_util::Capture;
use af_wire::usage::LineKind;
use afd_billing::biller::{Biller as _, Funds};
use afd_billing::{Nanos, Posture, TrancheConfig, settler};
use afd_db::test_util::mint_id;
use tokio::sync::Barrier;
use tokio::task::JoinSet;

use crate::fixture::{Scene, log_event, rated_line};

const HIGH_BALANCE_NANOS: i64 = 150_000_000_000;
const REPORTS_PER_REPLICA: usize = 100;
const PER_REPORT_SPEND_NANOS: i64 = 20_000_000;
const HEADROOM_NANOS: i64 = 1_000_000;

/// 200 concurrent usage reports across 2 simulated replicas lock the wallet only
/// once per tranche replenishment, crashing replica 2 returns its unused tranche
/// after the 30s TTL, and mid-run exhaustion refuses continuation cleanly.
#[tokio::test(flavor = "multi_thread")]
async fn integration_credit_tranche_bounds_overdraft_and_reclaims_crashed_replica_ttl() {
    let _serial = crate::fixture::serial_guard().await;
    let capture = Capture::install();
    let leased_series = [
        (semconv::LABEL_TIER, TrancheTier::High.as_str()),
        (semconv::LABEL_OUTCOME, TrancheOutcome::Leased.as_str()),
    ];
    let family = BILLING_TRANCHE_REPLENISHMENTS_TOTAL.wire_name();
    let leased_before = capture.sum(family, &leased_series);

    let scene = Scene::create(HIGH_BALANCE_NANOS, "24").await;
    let replica_one = Arc::new(scene.replica(TrancheConfig::default()));
    let replica_two = Arc::new(scene.replica(TrancheConfig::default()));

    run_two_hundred_concurrent_reports(&scene, &replica_one, &replica_two).await;
    assert_two_tranches_leased(&scene, &capture, family, &leased_series, leased_before).await;

    assert_eq!(
        replica_one
            .release_all_tranches()
            .await
            .expect("graceful drain of replica 1"),
        1
    );
    // Once draining, a subsequent deduct must not lease a fresh orphaned tranche.
    let during_drain = replica_one
        .deduct(
            &scene.payer(),
            None,
            Nanos::from_i64(PER_REPORT_SPEND_NANOS),
            Nanos::from_i64(HEADROOM_NANOS),
        )
        .await
        .expect("deduct during drain answers");
    assert_eq!(during_drain, Funds::Covered);
    assert_eq!(
        replica_one.active_tranche_count(),
        0,
        "draining replica must never cache a fresh tranche"
    );
    reclaim_crashed_replica_tranche(&scene, replica_two).await;
    verify_mid_run_exhaustion().await;
    scene.close().await;
}

async fn assert_two_tranches_leased(
    scene: &Scene,
    capture: &Capture,
    family: &str,
    leased_series: &[(&str, &str)],
    leased_before: u64,
) {
    let tranche_rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM billing.credit_tranches WHERE tenant_id = $1")
            .bind(&scene.tenant)
            .fetch_one(&mut *scene.db.acquire().await.expect("count tranches"))
            .await
            .expect("read tranche count");
    assert_eq!(
        tranche_rows, 2,
        "200 concurrent usage reports across 2 replicas must lease exactly 2 tranches"
    );
    assert!(
        capture.sum(family, leased_series) >= leased_before + 2,
        "tranche replenishment metric must record both leases"
    );
}

async fn reclaim_crashed_replica_tranche(
    scene: &Scene,
    replica_two: Arc<afd_billing::TrancheBiller>,
) {
    // Drop replica 2 without graceful drain to simulate a hard replica crash,
    // advance its tranche past the 30s TTL, and verify settler reclaims reserved_nanos.
    let crashed_replica_id = replica_two.replica_id().clone();
    drop(replica_two);
    sqlx::query(
        "UPDATE billing.credit_tranches \
            SET expires_at = clock_timestamp() - interval '31 seconds' \
          WHERE tenant_id = $1 AND replica_id = $2",
    )
    .bind(&scene.tenant)
    .bind(&crashed_replica_id)
    .execute(&mut *scene.db.acquire().await.expect("expire crashed tranche"))
    .await
    .expect("advance crashed tranche past 30s TTL");

    let settled = settler::settle_all(&scene.db, clock::now())
        .await
        .expect("settler drains usage and reclaims expired tranche");
    assert!(settled.expired_high_tranches >= 1);

    let total_spend =
        i64::try_from(REPORTS_PER_REPLICA * 2).expect("count") * PER_REPORT_SPEND_NANOS;
    assert_eq!(
        scene.wallet_state().await,
        (HIGH_BALANCE_NANOS - total_spend, 0),
        "exact spend debited and crashed replica's reserved_nanos fully reclaimed"
    );
}

async fn run_two_hundred_concurrent_reports(
    scene: &Scene,
    replica_one: &Arc<afd_billing::TrancheBiller>,
    replica_two: &Arc<afd_billing::TrancheBiller>,
) {
    let barrier = Arc::new(Barrier::new(REPORTS_PER_REPLICA * 2));
    let mut tasks = JoinSet::new();
    for idx in 0..(REPORTS_PER_REPLICA * 2) {
        let biller = if idx % 2 == 0 {
            Arc::clone(replica_one)
        } else {
            Arc::clone(replica_two)
        };
        let barrier = Arc::clone(&barrier);
        let db = scene.db.clone();
        let payer = scene.payer();
        let tenant = scene.tenant.clone();
        let workspace = scene.workspace.clone();
        let fleet = scene.fleet.clone();
        tasks.spawn(async move {
            let sub_scene = Scene {
                db,
                tenant,
                workspace,
                fleet,
            };
            let attempt = mint_id();
            barrier.wait().await;
            let spent = log_event(
                &sub_scene,
                &attempt,
                Posture::Platform,
                vec![rated_line(
                    LineKind::Model,
                    0,
                    PER_REPORT_SPEND_NANOS,
                    clock::now(),
                )],
            )
            .await;
            let funds = biller
                .deduct(
                    &payer,
                    Some(&attempt),
                    spent,
                    Nanos::from_i64(HEADROOM_NANOS),
                )
                .await
                .expect("deduct succeeds");
            assert_eq!(funds, Funds::Covered);
        });
    }
    while let Some(joined) = tasks.join_next().await {
        joined.expect("usage report task finishes");
    }
}

async fn verify_mid_run_exhaustion() {
    let low = Scene::create(20_000_000, "8").await;
    let replica = low.replica(TrancheConfig::default());
    let exhausted = replica
        .deduct(
            &low.payer(),
            None,
            Nanos::from_i64(30_000_000),
            Nanos::from_i64(HEADROOM_NANOS),
        )
        .await
        .expect("exhaustion deduct answers");
    assert!(
        matches!(exhausted, Funds::Short { .. }),
        "mid-run spend past wallet balance must return Funds::Short: {exhausted:?}"
    );
    low.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn integration_tranche_edges_config_check_balance_missing_wallet_and_unused_release() {
    let _serial = crate::fixture::serial_guard().await;
    let scene = Scene::create(HIGH_BALANCE_NANOS, "24").await;
    let cfg = TrancheConfig::default();
    let replica = scene.replica(cfg);
    assert_eq!(replica.config().tranche_ttl, cfg.tranche_ttl);

    // 1. check() and balance() on TrancheBiller before and after leasing a tranche.
    let payer = scene.payer();
    let ask = afd_billing::biller::Ask {
        work: afd_billing::biller::WorkKey::FleetRun(mint_id()),
        payer: payer.clone(),
        next: Nanos::from_i64(1),
    };
    assert_eq!(replica.check(&ask).await.expect("check"), Funds::Covered);
    assert!(
        replica
            .balance(&payer)
            .await
            .expect("balance")
            .balance
            .as_i64()
            > 0
    );

    // 2. Reserve with floor = 0 leases a tranche with consumed_nanos == 0; then a deduct
    //    exceeding remaining retires & releases the unused tranche (`tranche/mod.rs:110,131-143`).
    let reserve_zero = afd_billing::biller::ReserveAsk {
        work: afd_billing::biller::WorkKey::FleetRun(mint_id()),
        payer: payer.clone(),
        posture: Posture::Platform,
        floor: Nanos::ZERO,
    };
    assert_eq!(
        replica.reserve(&reserve_zero).await.expect("reserve 0"),
        Funds::Covered
    );
    assert_eq!(
        replica.check(&ask).await.expect("local check"),
        Funds::Covered
    );
    let oversized = replica
        .deduct(
            &payer,
            None,
            Nanos::from_i64(cfg.high_size_nanodollars + 1),
            Nanos::from_i64(1),
        )
        .await
        .expect("retire unused tranche");
    assert_eq!(oversized, Funds::Covered);
    verify_mid_low_and_missing_wallet_edges(&replica, cfg).await;
    scene.close().await;
}

async fn verify_mid_low_and_missing_wallet_edges(
    replica: &afd_billing::TrancheBiller,
    cfg: TrancheConfig,
) {
    // 3. Mid-tier tranche lease + release exercises Mid tier parsing (`store.rs:204`).
    let mid_scene = Scene::create(cfg.mid_threshold_nanodollars + 1_000_000_000, "24").await;
    let mid_replica = mid_scene.replica(cfg);
    let mid_reserve = afd_billing::biller::ReserveAsk {
        work: afd_billing::biller::WorkKey::FleetRun(mint_id()),
        payer: mid_scene.payer(),
        posture: Posture::Platform,
        floor: Nanos::ZERO,
    };
    assert_eq!(
        mid_replica
            .reserve(&mid_reserve)
            .await
            .expect("mid reserve"),
        Funds::Covered
    );
    assert_eq!(
        mid_replica
            .release_all_tranches()
            .await
            .expect("release mid"),
        1
    );

    // 4. Low-balance hold + immediate mark_attempt_settled(has_usage = false) releases hold (`store.rs:151-154`).
    let low_scene = Scene::create(100_000_000, "24").await;
    let low_replica = low_scene.replica(cfg);
    let hold_attempt = mint_id();
    let low_reserve = afd_billing::biller::ReserveAsk {
        work: afd_billing::biller::WorkKey::FleetRun(hold_attempt.clone()),
        payer: low_scene.payer(),
        posture: Posture::Platform,
        floor: Nanos::from_i64(1_000_000),
    };
    assert_eq!(
        low_replica
            .reserve(&low_reserve)
            .await
            .expect("hold reserve"),
        Funds::Covered
    );
    // Re-reserving the same attempt hits the already-held branch (`tranche/mod.rs:215`).
    assert_eq!(
        low_replica
            .reserve(&low_reserve)
            .await
            .expect("hold re-reserve"),
        Funds::Covered
    );
    low_replica
        .mark_attempt_settled(&hold_attempt, false)
        .await
        .expect("immediate hold release");

    // 5. Missing wallet returns Err from both lease_tranche (`169`) and reserve_hold (`210`).
    let ghost = mint_id();
    let ghost_payer = afd_billing::biller::Account {
        tenant: ghost.clone(),
        workspace: ghost,
    };
    let ghost_reserve = afd_billing::biller::ReserveAsk {
        work: afd_billing::biller::WorkKey::FleetRun(mint_id()),
        payer: ghost_payer,
        posture: Posture::Platform,
        floor: Nanos::from_i64(1),
    };
    let _missing_err = replica
        .reserve(&ghost_reserve)
        .await
        .expect_err("missing wallet must fail");

    low_scene.close().await;
    mid_scene.close().await;
}
