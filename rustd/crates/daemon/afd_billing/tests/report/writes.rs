//! What one write of usage lines charges: the rollup rows and the wallet move
//! in the inserting statement, once per line, under each line's own UTC day,
//! and concurrent writes on shared rows finish without a deadlock.

use super::fixture::{self, Fixture, Line};
use af_wire::usage::LineKind;
use afd_billing::report::{self, dimension};
use afd_db::DbRole;
use afd_db::test_util::{FleetSeed, TestDatabase, WorkspaceSeed, mint_id};
use sqlx::Connection as _;
use std::sync::Arc;
use tokio::sync::Barrier;
use tokio::task::JoinSet;

/// Writers released together on the same rollup rows.
const WRITERS: usize = 100;
/// Connections they share: enough that several write at once.
const POOL: &str = "16";

/// The statement-level triggers on `billing.usage_events`, in the order
/// Postgres fires them: by name.
const STATEMENT_TRIGGERS: &str = "\
SELECT tgname::text FROM pg_trigger
 WHERE tgrelid = 'billing.usage_events'::regclass AND NOT tgisinternal AND (tgtype & 1) = 0
 ORDER BY tgname";

/// A run across UTC midnight, written a day at a time and then again whole,
/// through the API login the product writes as: each day's lines land in that
/// day's rollup row, the run counts once on its first runtime slice's day, the
/// repeat adds nothing, and the report's days sum to the lines.
#[tokio::test]
async fn the_report_sums_lines_by_day() {
    let f = Fixture::shared().await;
    let fleet = fixture::id();
    let mut first = Line::runtime(&f.tenant, &fleet, 17);
    first.at = "2026-10-09T23:59:59.900Z";
    let mut call = first.next(LineKind::Model, 0, 5);
    call.at = "2026-10-09T23:59:59.950Z";
    let mut slice = first.next(LineKind::Runtime, 60_000, 19);
    slice.at = "2026-10-10T00:00:00Z";
    let mut later = first.next(LineKind::Model, 1, 7);
    later.at = "2026-10-10T00:00:01Z";
    let whole = [first.clone(), call.clone(), slice.clone(), later.clone()];
    fixture::seed(&f.api, &[first, call]).await;
    fixture::seed(&f.api, &[slice, later]).await;
    fixture::seed(&f.api, &whole).await;

    let days: Vec<_> = fixture::usage_daily(&f.admin, &f.tenant)
        .await
        .into_iter()
        .map(|row| (row.day, row.charged_nanos, row.line_count))
        .collect();
    assert_eq!(
        days,
        [
            ("2026-10-09".to_owned(), 22, 2),
            ("2026-10-10".to_owned(), 26, 2)
        ]
    );
    assert_eq!(
        fixture::usage_daily(&f.admin, &f.tenant).await,
        fixture::ledger_daily(&f.admin, &f.tenant).await,
        "the rollup is the lines, summed by day"
    );
    let runs: Vec<_> = fixture::runs_daily(&f.admin, &f.tenant)
        .await
        .into_iter()
        .map(|row| (row.day, row.runs))
        .collect();
    assert_eq!(runs, [("2026-10-09".to_owned(), 1)]);
    assert_eq!(
        fixture::balance(&f.admin, &f.tenant).await,
        fixture::BALANCE - 48
    );

    let mut request = fixture::request();
    request.filter.fleet = Some(fleet);
    let report = f.billing.report(&f.tenant, &request).await.unwrap();
    assert_eq!(fixture::summary(&report).activity_count, Some(1));
    assert_eq!(fixture::summary(&report).charged_nanos, 48);
    let mut by_day: Vec<_> = report
        .aggregates
        .iter()
        .filter(|row| row.dimension == dimension::DAY && row.charged_nanos > 0)
        .map(|row| (row.day.unwrap().to_string(), row.charged_nanos))
        .collect();
    by_day.sort();
    assert_eq!(
        by_day,
        [("2026-10-09".to_owned(), 22), ("2026-10-10".to_owned(), 26)]
    );
    f.close().await;
}

/// A line created before a month ends counts in that month, whenever the
/// report is read.
#[tokio::test]
async fn a_line_counts_in_the_month_it_was_written() {
    let f = Fixture::shared().await;
    let mut first = Line::runtime(&f.tenant, &f.fleet, 17);
    first.at = "2026-10-31T23:59:59.999Z";
    let mut call = first.next(LineKind::Model, 0, 5);
    call.at = "2026-11-01T00:00:00Z";
    fixture::seed(&f.admin, &[first, call]).await;
    let mut request = fixture::request();
    request.window.through = fixture::instant("2026-10-31T23:59:59.999Z");
    let october = f.billing.report(&f.tenant, &request).await.unwrap();
    let total = fixture::summary(&october);
    assert_eq!(
        (total.charged_nanos, total.line_count, total.activity_count),
        (17, 1, Some(1))
    );
    request.window.from = fixture::instant("2026-11-01T00:00:00Z");
    request.window.through = fixture::instant("2026-11-30T23:59:59.999Z");
    let november = f.billing.report(&f.tenant, &request).await.unwrap();
    let total = fixture::summary(&november);
    assert_eq!(
        (total.charged_nanos, total.line_count, total.activity_count),
        (5, 1, Some(0))
    );
    f.close().await;
}

/// A payer erased after its work ran still joins the rollup: the rollup keeps
/// opaque identifiers, as the ledger does, so a missing tenant or wallet
/// cannot refuse the write that logs the line.
#[tokio::test]
async fn an_erased_payer_joins_the_rollup() {
    let f = Fixture::shared().await;
    let erased = fixture::id();
    fixture::seed(&f.admin, &[Line::runtime(&erased, &fixture::id(), 13)]).await;
    let usage = fixture::usage_daily(&f.admin, &erased).await;
    assert_eq!(
        usage
            .iter()
            .map(|row| (row.charged_nanos, row.line_count))
            .collect::<Vec<_>>(),
        [(13, 1)]
    );
    let runs = fixture::runs_daily(&f.admin, &erased).await;
    assert_eq!(runs.iter().map(|row| row.runs).sum::<i64>(), 1);
    f.close().await;
}

/// One statement trigger enqueues usage events without locking derived billing
/// tables, and no row-level AFTER INSERT trigger remains on `billing.usage_events`.
#[tokio::test]
async fn the_wallet_debit_fires_after_the_rollups() {
    let f = Fixture::shared().await;
    let fired: Vec<String> = sqlx::query_scalar(STATEMENT_TRIGGERS)
        .fetch_all(&mut *f.admin.acquire().await.unwrap())
        .await
        .unwrap();
    assert_eq!(fired, ["trg_usage_events_enqueue"]);
    let row_after_insert: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_trigger \
         WHERE tgrelid = 'billing.usage_events'::regclass AND NOT tgisinternal \
           AND (tgtype & 1) <> 0 AND (tgtype & 4) <> 0 AND (tgtype & 2) = 0",
    )
    .fetch_one(&mut *f.admin.acquire().await.unwrap())
    .await
    .unwrap();
    assert_eq!(
        row_after_insert, 0,
        "no row-level AFTER INSERT trigger remains"
    );
    f.close().await;
}

/// Inserting 20 usage events in one statement updates `fleet.activity_counters`
/// zero times on insert and once when the async settler drains the batch
/// (verified via `pg_stat_get_xact_tuples_updated`), a subsequent NULL
/// `fleet_name` preserves the existing name in `billing.usage_daily`, and
/// `EXPLAIN` scans only `billing.usage_daily` (no `billing.runs_daily`).
#[tokio::test]
async fn integration_usage_lines_single_trigger_and_fleet_name_preserved() {
    let f = Fixture::shared().await;
    let workspace = mint_id();
    let fleet = mint_id();
    let mut admin = f.admin.acquire().await.unwrap();
    WorkspaceSeed::new(&workspace, &f.tenant)
        .insert(&mut *admin)
        .await
        .unwrap();
    FleetSeed::new(&fleet, &workspace, &f.tenant, "active")
        .name(fixture::FLEET_NAME)
        .insert(&mut *admin)
        .await
        .unwrap();
    drop(admin);

    // Seed the counter row first so the 20-event batch exercises the ON CONFLICT UPDATE path.
    fixture::seed(&f.api, &[Line::runtime(&f.tenant, &fleet, 5)]).await;

    let mut conn = f.api.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    let run_id = mint_id();
    let ids: Vec<_> = (0..20).map(|_| mint_id()).collect();
    sqlx::query(
        "INSERT INTO billing.usage_events (id, run_id, seq, kind, tenant_id, workspace_id, fleet_id, fleet_name, turn_id, provider, model, posture, requested_at, input_token_count, cached_input_token_count, cache_write_token_count, cache_write_5m_token_count, cache_write_1h_token_count, output_token_count, runtime_ms, unpriced_token_count, charged_nanos, created_at) \
         SELECT id, $2, seq, 'model', $3, $4, $5, $6, $5, $7, $7, 'platform', $8::timestamptz, 10, 0, 0, 0, 0, 5, 0, 0, 10, $8::timestamptz \
           FROM unnest($1::uuid[], $9::bigint[]) AS src(id, seq)",
    )
    .bind(ids)
    .bind(&run_id)
    .bind(&f.tenant)
    .bind(&workspace)
    .bind(&fleet)
    .bind(fixture::FLEET_NAME)
    .bind(fixture::MODEL_A)
    .bind(fixture::AT)
    .bind((0_i64..20).collect::<Vec<_>>())
    .execute(&mut *tx)
    .await
    .unwrap();
    let xact_updates =
        "SELECT pg_stat_get_xact_tuples_updated('fleet.activity_counters'::regclass)";
    assert_eq!(
        sqlx::query_scalar::<_, i64>(xact_updates)
            .fetch_one(&mut *tx)
            .await
            .unwrap(),
        0
    );
    afd_billing::settler::settle_batch_on(
        &mut tx,
        afd_billing::settler::DEFAULT_BATCH_LIMIT,
        af_core::clock::now(),
    )
    .await
    .unwrap();
    let updated: i64 = sqlx::query_scalar(xact_updates)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        updated, 1,
        "20 usage events must update fleet.activity_counters once, not 20 times"
    );

    assert_null_fleet_name_preserved(&mut conn, &f.api, &f.tenant, &workspace, &fleet).await;
    drop(conn);
    f.close().await;
}

async fn assert_null_fleet_name_preserved(
    conn: &mut sqlx::PgConnection,
    db: &afd_db::Db,
    tenant: &af_core::id::Uuid7,
    workspace: &af_core::id::Uuid7,
    fleet: &af_core::id::Uuid7,
) {
    // A later event with NULL fleet_name must preserve the stored fleet_name.
    sqlx::query(
        "INSERT INTO billing.usage_events \
            (id, run_id, seq, kind, tenant_id, workspace_id, fleet_id, fleet_name, turn_id, \
             provider, model, posture, requested_at, input_token_count, cached_input_token_count, \
             cache_write_token_count, cache_write_5m_token_count, cache_write_1h_token_count, \
             output_token_count, runtime_ms, unpriced_token_count, charged_nanos, created_at) \
         VALUES ($1, $2, 99, 'model', $3, $4, $5, NULL, $5, $6, $6, 'platform', \
                 $7::timestamptz, 1, 0, 0, 0, 0, 1, 0, 0, 3, $7::timestamptz)",
    )
    .bind(mint_id())
    .bind(mint_id())
    .bind(tenant)
    .bind(workspace)
    .bind(fleet)
    .bind(fixture::MODEL_A)
    .bind(fixture::AT)
    .execute(&mut *conn)
    .await
    .unwrap();
    afd_billing::settler::settle_all(db, af_core::clock::now())
        .await
        .unwrap();
    let kept_name: Option<String> = sqlx::query_scalar(
        "SELECT fleet_name FROM billing.usage_daily \
          WHERE tenant_id = $1 AND fleet_id = $2 AND model = $3",
    )
    .bind(tenant)
    .bind(fleet)
    .bind(fixture::MODEL_A)
    .fetch_one(&mut *conn)
    .await
    .unwrap();
    assert_eq!(kept_name.as_deref(), Some(fixture::FLEET_NAME));

    let (plan,): (serde_json::Value,) =
        report::aggregates_query(super::plans::explain, tenant, &fixture::request())
            .fetch_one(&mut *conn)
            .await
            .unwrap();
    let text = plan.to_string();
    assert!(
        text.contains("usage_daily"),
        "EXPLAIN must read billing.usage_daily: {text}"
    );
    assert!(
        !text.contains("runs_daily"),
        "billing.runs_daily must be gone: {text}"
    );
}

/// Every run has a slice on each of two days, on one fleet and model, so every
/// write updates the same two rollup rows and the one wallet; half list the
/// days in the other order. The triggers write rows in key order, so every
/// write finishes, and each line is charged once.
#[tokio::test(flavor = "multi_thread")]
async fn opposite_order_writes_on_shared_rows_finish_without_deadlock() {
    let f = Fixture::shared().await;
    let api = TestDatabase::shared()
        .open(DbRole::Api, &[("DATABASE_POOL_SIZE_API", POOL)])
        .await;
    let barrier = Arc::new(Barrier::new(WRITERS));
    let mut writing = JoinSet::new();
    for run in 0..WRITERS {
        let money = i64::try_from(run).unwrap();
        let (start, end) = if run % 2 == 0 {
            ("2026-10-21T12:00:00Z", "2026-10-20T12:00:00Z")
        } else {
            ("2026-10-20T12:00:00Z", "2026-10-21T12:00:00Z")
        };
        let mut first = Line::runtime(&f.tenant, &f.fleet, money + 1);
        first.at = start;
        let mut slice = first.next(LineKind::Runtime, 60_000, money + 1_000);
        slice.at = end;
        let (api, barrier) = (api.clone(), Arc::clone(&barrier));
        writing.spawn(async move {
            barrier.wait().await;
            // A deadlock aborts one side with SQLSTATE 40P01, which fails here.
            fixture::seed(&api, &[first, slice]).await;
        });
    }
    while let Some(joined) = writing.join_next().await {
        joined.unwrap();
    }
    let written = fixture::written(&f.admin, &f.tenant).await;
    let usage: Vec<_> = written
        .usage
        .iter()
        .map(|row| (row.day.as_str(), row.charged_nanos, row.line_count))
        .collect();
    assert_eq!(
        usage,
        [("2026-10-20", 55_000, 100), ("2026-10-21", 55_000, 100)]
    );
    let runs: Vec<_> = written
        .runs
        .iter()
        .map(|row| (row.day.as_str(), row.runs))
        .collect();
    assert_eq!(runs, [("2026-10-20", 50), ("2026-10-21", 50)]);
    assert_eq!(written.balance, fixture::BALANCE - 110_000);
    assert_eq!(written.ledger, (200, 110_000));
    api.close().await;
    f.close().await;
}
