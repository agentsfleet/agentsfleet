//! One host's renewals in one statement: each run answered on
//! its own, every write under its own fence, and the frame's statements
//! counted.
//!
//! Named `integration_*`; `make test-integration` runs them.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::error_code::{ErrorCode, RUN_LOST};
use af_core::id::Uuid7;
use af_core::test_util::trace::Capture;
use af_wire::report::RenewRequest;
use af_wire::usage::LineKind;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{self, Window as Counted};
use afd_fleet::run::renew::Renewals;
use jiff::Timestamp;

use crate::report_seed::{Held, held_in};
use crate::rows::Row;
use crate::support::Fixtures;

/// The run's runtime lines, as `(seq, runtime_ms)`.
const RUNTIME_LINES: &str = "SELECT seq, runtime_ms FROM billing.usage_lines \
     WHERE run_id = $1 AND kind = $2 ORDER BY seq";

/// Renews `runs` on `held`'s host in one frame, on a fresh run service.
pub(crate) async fn frame(
    held: &Held,
    runs: &[&Uuid7],
    funds_due: bool,
) -> Vec<afd_fleet::Result<Timestamp>> {
    frame_on(&held.fixtures.plane(), held, runs, funds_due).await
}

/// [`frame`], on `plane`: a long-lived service keeps its caches between frames.
async fn frame_on(
    plane: &afd_fleet::run::RunService,
    held: &Held,
    runs: &[&Uuid7],
    funds_due: bool,
) -> Vec<afd_fleet::Result<Timestamp>> {
    plane
        .renew_batch(Renewals {
            runner_id: &held.runner,
            runs: runs
                .iter()
                .map(|run| ((*run).clone(), RenewRequest::default()))
                .collect(),
            funds_due,
            now: held.now,
            kept: std::collections::HashMap::new(),
        })
        .await
}

/// Each answer's refusal code, or `None` where it extended.
pub(crate) fn codes(answers: &[afd_fleet::Result<Timestamp>]) -> Vec<Option<ErrorCode>> {
    answers
        .iter()
        .map(|answer| answer.as_ref().err().map(afd_fleet::Error::code))
        .collect()
}

async fn runtime_lines(held: &Held, run: &Uuid7) -> Vec<(i64, i64)> {
    sqlx::query_as(RUNTIME_LINES)
        .bind(run)
        .bind(LineKind::Runtime.as_str())
        .fetch_all(&mut *held.fixtures.database.acquire().await.expect("observer"))
        .await
        .expect("runtime lines")
}

// Value: protects=one statement renews a host's live runs, a run hours old
// among them, and refuses the rest each on its own; fails_when=a refused run
// blocks or extends another, a run is refused for its age, or the frame costs
// more than its pre-read and statement once caches are warm; why_new=renewal
// was about ten statements a run, and the 12-hour ceiling is gone (M253_003
// §8); seam=none; no_claim=a run with a durable task, which keeps the per-run
// path.
#[tokio::test]
async fn host_batch_extends_live_refuses_fenced() {
    let held = held_in(Fixtures::create_isolated().await).await;
    let reassigned = held.hold_another().await;
    let old = held.hold_another().await;
    held.fixtures
        .lapse_holder(&reassigned.run, &reassigned.fleet)
        .await;
    crate::seed::select_fleet(&held.runs, &held.spare, &reassigned.fleet)
        .await
        .expect("the spare is reassigned the lapsed fleet");
    held.fixtures
        .age(
            Row::Run(&old.run),
            "created_at",
            std::time::Duration::from_hours(13),
        )
        .await;
    held.run_a_slice().await;
    let runs = [&held.issued.run_id, &reassigned.run, &old.run];
    // Warms the price and definition caches, so the counted frame is a
    // steady-state tick's.
    let plane = held.fixtures.plane();
    let _warm = frame_on(&plane, &held, &runs, false).await;
    held.run_a_slice().await;

    let owner = held.fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let window = Counted::open(&owner).await;
    let log = Capture::install();
    let answers = frame_on(&plane, &held, &runs, false).await;
    let ran = window.close().await;
    let refusals: Vec<_> = log
        .events()
        .into_iter()
        .filter(|line| line.field("event") == Some("renew_batch_refused"))
        .map(|line| {
            (
                line.field("run_id").map(str::to_owned),
                line.field("verdict").map(str::to_owned),
            )
        })
        .collect();
    drop(log);

    assert_eq!(
        codes(&answers),
        [None, Some(RUN_LOST), None],
        "a run thirteen hours old renews: {answers:?}"
    );
    assert_eq!(
        refusals,
        [(
            Some(reassigned.run.as_str().to_owned()),
            Some("lost".to_owned())
        )],
        "each refusal the per-run path answers silently is named once"
    );
    let heads: Vec<String> = ran
        .statements()
        .iter()
        .map(|(text, calls)| format!("{calls}x {}", text.chars().take(90).collect::<String>()))
        .collect();
    assert_eq!(ran.total(), 2, "the pre-read and the statement: {heads:#?}");
    assert_eq!(
        runtime_lines(&held, &held.issued.run_id).await.len(),
        2,
        "two slices billed"
    );
    assert!(
        runtime_lines(&held, &reassigned.run).await.is_empty(),
        "the reassigned run bills nothing"
    );
    owner.close().await;
    held.fixtures.cleanup().await;
}

/// Reads `(n_tup_upd, n_tup_hot_upd)` for `thread.runs`, clearing the session
/// stat snapshot first so freshly flushed shared-memory counters are visible.
async fn runs_update_stats(owner: &afd_db::Db) -> (i64, i64) {
    let mut connection = owner.acquire().await.expect("stats observer");
    sqlx::query("SELECT pg_stat_clear_snapshot()")
        .execute(&mut *connection)
        .await
        .expect("clear pgstat snapshot");
    sqlx::query_as(
        "SELECT COALESCE(n_tup_upd, 0), COALESCE(n_tup_hot_upd, 0) \
         FROM pg_stat_user_tables WHERE schemaname = 'thread' AND relname = 'runs'",
    )
    .fetch_one(&mut *connection)
    .await
    .expect("thread.runs stat row")
}

/// Verifies Postgres plans the unbilled-run lookup on `idx_runs_runner_id_unbilled`.
async fn assert_unbilled_index_plan(owner: &afd_db::Db, runner: &Uuid7) {
    use sqlx::Connection as _;
    let mut connection = owner.acquire().await.expect("explain observer");
    let mut tx = connection.begin().await.expect("explain tx");
    sqlx::query("SET LOCAL enable_seqscan = off")
        .execute(&mut *tx)
        .await
        .expect("disable seqscan");
    let lines: Vec<String> = sqlx::query_scalar(
        "EXPLAIN SELECT 1 FROM thread.runs WHERE runner_id = $1 AND billed_at IS NULL",
    )
    .bind(runner)
    .fetch_all(&mut *tx)
    .await
    .expect("explain unbilled index");
    tx.rollback().await.expect("rollback explain tx");
    let plan_text = lines.join("\n");
    assert!(
        plan_text.contains("idx_runs_runner_id_unbilled"),
        "unbilled lookup must match idx_runs_runner_id_unbilled:\n{plan_text}"
    );
}

/// Verifies `runner.history` stays free of run rows while the history view derives both.
async fn assert_derived_run_history(held: &Held, owner: &afd_db::Db) {
    let run_history_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM runner.history WHERE runner_id = $1 AND event_type = ANY($2::text[])",
    )
    .bind(&held.runner)
    .bind(["run_acquired", "run_released"])
    .fetch_one(&mut *owner.acquire().await.expect("history observer"))
    .await
    .expect("count runner.history run rows");
    assert_eq!(
        run_history_rows, 0,
        "runner.history must hold zero run_acquired/run_released rows"
    );
    let filter = afd_runner::RunnerHistoryFilter::new(
        vec![
            afd_api_wire::admin::RunnerEventType::RunAcquired,
            afd_api_wire::admin::RunnerEventType::RunReleased,
        ],
        None,
        None,
    )
    .expect("valid runner history filter");
    // Pin settled_at to created_at so both synthetic rows share (created_at, id)
    // and prove 1-per-page keyset pagination does not drop run_acquired.
    let mut pin_conn = owner.acquire().await.expect("owner connection");
    sqlx::query("UPDATE thread.runs SET settled_at = created_at WHERE id = $1")
        .bind(&held.issued.run_id)
        .execute(&mut *pin_conn)
        .await
        .expect("pin settled_at to created_at");
    drop(pin_conn);
    let first = held
        .fixtures
        .runners()
        .runner_history(&held.runner, &filter, None, 1)
        .await
        .expect("first derived history page reads");
    assert_eq!(first.total(), 2);
    assert_eq!(
        first
            .items()
            .iter()
            .map(|item| item.event_type)
            .collect::<Vec<_>>(),
        vec![afd_api_wire::admin::RunnerEventType::RunReleased]
    );
    let boundary = first
        .next_cursor()
        .expect("same-millisecond pair must produce a tie-breaking cursor");
    assert_eq!(boundary.event_type(), Some("run_released"));
    let second = held
        .fixtures
        .runners()
        .runner_history(&held.runner, &filter, Some(boundary), 1)
        .await
        .expect("second derived history page reads");
    assert_eq!(second.total(), 2);
    assert!(second.next_cursor().is_none());
    assert_eq!(
        second
            .items()
            .iter()
            .map(|item| item.event_type)
            .collect::<Vec<_>>(),
        vec![afd_api_wire::admin::RunnerEventType::RunAcquired],
        "same-millisecond pagination must retain run_acquired after run_released"
    );
}

// Value: protects=M265_002 S7 + NEW-9: run renewals perform HOT updates on
// thread.runs, runner.history skips run_acquired/run_released while the runner
// history view still derives both from thread.runs, and unbilled-run checks
// use idx_runs_runner_id_unbilled.
#[tokio::test]
async fn integration_run_renewals_are_hot_updates_and_runner_history_skips_runs() {
    const RENEWAL_COUNT: i64 = 5;
    let held = held_in(Fixtures::create_isolated().await).await;
    let owner = held.fixtures.open(DbRole::Migrator).await;
    let mut rel_conn = owner.acquire().await.expect("owner connection");
    let reloptions: Option<Vec<String>> =
        sqlx::query_scalar("SELECT reloptions FROM pg_class WHERE oid = 'thread.runs'::regclass")
            .fetch_one(&mut *rel_conn)
            .await
            .expect("thread.runs reloptions read");
    drop(rel_conn);
    assert!(
        reloptions
            .as_deref()
            .is_some_and(|opts| opts.iter().any(|opt| opt == "fillfactor=80")),
        "thread.runs must be created WITH (fillfactor = 80), got {reloptions:?}"
    );
    let renew_db = held.fixtures.open(DbRole::Api).await;
    let mut renew_plane = held.fixtures.plane();
    renew_plane.runs = afd_fleet::run::Runs::new(
        renew_db.clone(),
        held.fixtures.bus().clone(),
        af_crypto::entropy::Entropy::new(),
    );
    let runs = [&held.issued.run_id];
    let (before_upd, before_hot) = runs_update_stats(&owner).await;

    for _ in 0..RENEWAL_COUNT {
        held.run_a_slice().await;
        let answers = frame_on(&renew_plane, &held, &runs, false).await;
        assert_eq!(codes(&answers), [None], "{answers:?}");
    }
    // Closing `renew_db` forces its backends to flush pending pgstat counters synchronously.
    drop(renew_plane);
    renew_db.close().await;
    let (after_upd, after_hot) = runs_update_stats(&owner).await;
    let delta_upd = after_upd - before_upd;
    let delta_hot = after_hot - before_hot;
    assert!(
        delta_hot >= RENEWAL_COUNT && delta_hot == delta_upd,
        "every renewal must be a HOT update on thread.runs: delta_upd={delta_upd} delta_hot={delta_hot}",
    );
    assert_unbilled_index_plan(&owner, &held.runner).await;

    let plane = held.fixtures.plane();
    let request = crate::integration_parked_sandbox::report::processed(&held, None);
    let mut untimed = af_observability::verb_span::VerbClock::untimed();
    plane
        .report_with(&held.runner, &request, held.now, None, &mut untimed)
        .await
        .expect("report settles");
    assert_derived_run_history(&held, &owner).await;

    drop(plane);
    owner.close().await;
    held.fixtures.cleanup().await;
}
