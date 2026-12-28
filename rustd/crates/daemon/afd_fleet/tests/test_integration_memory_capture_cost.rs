//! Statement cost and refusal parity for fenced report memory capture.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::borrow::Cow;

use af_core::error_code;
use af_crypto::entropy::Entropy;
use af_observability::metrics::declared::memory;
use af_observability::test_util::Capture;
use af_wire::memory::{MemoryDelta, MemoryPushRequest, Visibility};
use afd_db::config::DbRole;
use afd_db::test_util::statements::{self, Window};
use afd_fleet::run::RunService;
use afd_memory::Memories;
use tokio::sync::Mutex;

use crate::report_seed::{Held, held, held_in, hold_another};
use crate::support::Fixtures;
use crate::test_integration_report_memory::report;

/// Serializes tests in this file that assert exact process-wide `memory_push_failures_total`
/// deltas under single-process `libtest` coverage runs.
static PUSH_METRIC_LOCK: Mutex<()> = Mutex::const_new(());

fn push_failures(metrics: &Capture) -> u64 {
    metrics.sum(memory::MEMORY_PUSH_FAILURES_TOTAL.wire_name(), &[])
}

fn learned() -> Vec<MemoryDelta<'static>> {
    vec![MemoryDelta {
        key: Cow::Borrowed("owner"),
        content: Cow::Borrowed("indy"),
        category: Cow::Borrowed("core"),
        visibility: Visibility::Fleet,
    }]
}

fn push(fencing_token: u64) -> MemoryPushRequest<'static> {
    MemoryPushRequest {
        fencing_token,
        memory: learned(),
    }
}

async fn assert_refused(
    plane: &RunService,
    metrics: &Capture,
    (runner, fleet, run_id): (
        &af_core::id::Uuid7,
        &af_core::id::Uuid7,
        &af_core::id::Uuid7,
    ),
    token: u64,
    expected: error_code::ErrorCode,
    now: jiff::Timestamp,
) {
    let fail_before = push_failures(metrics);
    let refusal = plane
        .capture_for_fleet(runner, fleet, run_id, &push(token), now)
        .await
        .expect_err("refused capture_for_fleet");
    assert_eq!(refusal.code(), expected);
    assert_eq!(push_failures(metrics) - fail_before, 0);
}

async fn run_report_window(owner: &afd_db::Db, plane: &RunService, run: &Held) -> statements::Ran {
    let body = report(run, run.fence.as_u64(), learned());
    let window = Window::open(owner).await;
    plane
        .report_with(
            &run.runner,
            &body,
            run.now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("holder report settles");
    window.close().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_report_memory_capture_drops_redundant_unlocked_fence() {
    let _guard = PUSH_METRIC_LOCK.lock().await;
    let metrics = Capture::install();
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let run = held_in(fixtures).await;
    let plane = run.fixtures.plane();

    let acq_before = run.fixtures.database.acquires();
    let fail_before = push_failures(&metrics);
    let ran = run_report_window(&owner, &plane, &run).await;
    assert_eq!(push_failures(&metrics) - fail_before, 0);
    // Eliminates the unlocked `self.fenced` checkout/query in `capture_for` (7 -> 6, 12 -> 11)
    // and folds `workspace_scrubber` metadata into one query (6 -> 5 checkouts, 11 -> 10 SQL);
    // `loops.runs` stays at 4.
    assert_eq!(
        run.fixtures.database.acquires() - acq_before,
        5,
        "{:?}",
        ran.statements()
    );
    assert_eq!(ran.total(), 10, "{:?}", ran.statements());
    assert_eq!(
        ran.calls_containing("loops.runs"),
        4,
        "{:?}",
        ran.statements()
    );
    assert_eq!(ran.calls_containing("statement_timestamp"), 0);

    let body = report(&run, run.fence.as_u64(), learned());
    let fail_before = push_failures(&metrics);
    let repeated = plane
        .report_with(
            &run.runner,
            &body,
            run.now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("repeated report settles");
    assert!(repeated.repeated);
    assert_eq!(push_failures(&metrics) - fail_before, 0);

    owner.close().await;
    run.fixtures.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_capture_for_preserves_run_not_found_refusals() {
    let _guard = PUSH_METRIC_LOCK.lock().await;
    let metrics = Capture::install();
    let run: Held = held().await;
    let (_other_run, other_fleet) = hold_another(&run).await;
    let plane = run.fixtures.plane();
    let token = run.fence.as_u64();
    let missing_fleet = afd_db::test_util::mint_id();
    for (runner, fleet) in [
        (&run.runner, &other_fleet),
        (&run.spare, &run.fleet),
        (&run.runner, &missing_fleet),
    ] {
        assert_refused(
            &plane,
            &metrics,
            (runner, fleet, &run.issued.run_id),
            token,
            error_code::RUN_NOT_FOUND,
            run.now,
        )
        .await;
    }
    let store = Memories::new(run.fixtures.database.clone(), Entropy::new());
    assert_eq!(
        store.load(&run.fleet).await.expect("own load").memory,
        Vec::new()
    );
    assert_eq!(
        store.load(&other_fleet).await.expect("other load").memory,
        Vec::new()
    );
    run.fixtures.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_capture_for_preserves_stale_fence_refusals() {
    let _guard = PUSH_METRIC_LOCK.lock().await;
    let metrics = Capture::install();
    let run: Held = held().await;
    let plane = run.fixtures.plane();
    let token = run.fence.as_u64();
    assert_refused(
        &plane,
        &metrics,
        (&run.runner, &run.fleet, &run.issued.run_id),
        token + 1,
        error_code::RUN_STALE_FENCING_TOKEN,
        run.now,
    )
    .await;
    run.supersede().await;
    assert_refused(
        &plane,
        &metrics,
        (&run.runner, &run.fleet, &run.issued.run_id),
        token,
        error_code::RUN_STALE_FENCING_TOKEN,
        run.now,
    )
    .await;
    let store = Memories::new(run.fixtures.database.clone(), Entropy::new());
    assert_eq!(
        store.load(&run.fleet).await.expect("own load").memory,
        Vec::new()
    );
    run.fixtures.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_capture_for_counts_push_failed_on_write_fault() {
    let _guard = PUSH_METRIC_LOCK.lock().await;
    let metrics = Capture::install();
    let fault_run = held().await;
    let (entropy, fault) = Entropy::new_mocked();
    fault.fail_next();
    let forgetful = RunService {
        durable_task_reports: None,
        memories: Memories::new(fault_run.fixtures.database.clone(), entropy),
        ..fault_run.fixtures.plane()
    };
    let fail_before = push_failures(&metrics);
    forgetful
        .report_with(
            &fault_run.runner,
            &report(&fault_run, fault_run.fence.as_u64(), learned()),
            fault_run.now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("faulted capture still settles report");
    assert_eq!(push_failures(&metrics) - fail_before, 1);
    drop(forgetful);
    fault_run.fixtures.cleanup().await;
}
