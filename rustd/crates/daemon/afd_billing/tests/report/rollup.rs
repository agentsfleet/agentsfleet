//! The daily rollup as a test reads it: its rows, the same sums computed from
//! the ledger lines, and everything one write of lines charges.

use af_core::id::Uuid7;
use af_wire::usage::LineKind;
use afd_db::Db;

use super::fixture::{balance, ledger};

/// The rollup rows of one tenant, in key order.
const SELECT_USAGE_DAILY: &str = "\
SELECT day::text AS day, fleet_id, model, charged_nanos,
       input_token_count AS input_tokens, output_token_count AS output_tokens, runtime_ms,
       line_count, run_count, unpriced_token_count AS unpriced_tokens
  FROM billing.usage_daily WHERE tenant_id = $1
 ORDER BY day, fleet_id NULLS FIRST, model";

/// The same key and sums, computed from the ledger lines alone.
const SELECT_LEDGER_DAILY: &str = "\
WITH opening AS (
    SELECT DISTINCT ON (run_id) id
      FROM billing.usage_events WHERE tenant_id = $1 AND runtime_ms > 0
     ORDER BY run_id, seq
)
SELECT (u.created_at AT TIME ZONE 'UTC')::date::text AS day, u.fleet_id, u.model,
       SUM(u.charged_nanos)::bigint AS charged_nanos, SUM(u.input_token_count)::bigint AS input_tokens,
       SUM(u.output_token_count)::bigint AS output_tokens, SUM(u.runtime_ms)::bigint AS runtime_ms,
       COUNT(*)::bigint AS line_count, COUNT(o.id)::bigint AS run_count,
       SUM(u.unpriced_token_count)::bigint AS unpriced_tokens
  FROM billing.usage_events u
  LEFT JOIN opening o ON o.id = u.id
 WHERE u.tenant_id = $1
 GROUP BY 1, u.fleet_id, u.model
 ORDER BY 1, u.fleet_id NULLS FIRST, u.model";

/// The run counts of one tenant from `billing.usage_daily`, grouped by day and fleet.
const SELECT_RUNS_DAILY: &str = "\
SELECT day::text AS day, fleet_id, SUM(run_count)::bigint AS runs
  FROM billing.usage_daily
 WHERE tenant_id = $1
 GROUP BY day, fleet_id
HAVING SUM(run_count) > 0
 ORDER BY day, fleet_id NULLS FIRST";

/// A run counted from the ledger: its smallest runtime line, on that line's
/// UTC day.
const SELECT_LEDGER_RUNS: &str = "\
SELECT (first.created_at AT TIME ZONE 'UTC')::date::text AS day,
       first.fleet_id, COUNT(*)::bigint AS runs
  FROM (SELECT DISTINCT ON (run_id) fleet_id, created_at
          FROM billing.usage_events WHERE tenant_id = $1 AND kind = $2
         ORDER BY run_id, seq) AS first
 GROUP BY 1, first.fleet_id
 ORDER BY 1, first.fleet_id NULLS FIRST";

/// One `billing.usage_daily` key and its sums.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(super) struct DailyRow {
    pub(super) day: String,
    pub(super) fleet_id: Option<Uuid7>,
    pub(super) model: String,
    pub(super) charged_nanos: i64,
    pub(super) input_tokens: i64,
    pub(super) output_tokens: i64,
    pub(super) runtime_ms: i64,
    pub(super) line_count: i64,
    pub(super) run_count: i64,
    pub(super) unpriced_tokens: i64,
}

/// One day+fleet run count.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(super) struct RunRow {
    pub(super) day: String,
    pub(super) fleet_id: Option<Uuid7>,
    pub(super) runs: i64,
}

pub(super) async fn usage_daily(db: &Db, tenant: &Uuid7) -> Vec<DailyRow> {
    sqlx::query_as(SELECT_USAGE_DAILY)
        .bind(tenant)
        .fetch_all(&mut *db.acquire().await.unwrap())
        .await
        .unwrap()
}

pub(super) async fn ledger_daily(db: &Db, tenant: &Uuid7) -> Vec<DailyRow> {
    sqlx::query_as(SELECT_LEDGER_DAILY)
        .bind(tenant)
        .fetch_all(&mut *db.acquire().await.unwrap())
        .await
        .unwrap()
}

pub(super) async fn runs_daily(db: &Db, tenant: &Uuid7) -> Vec<RunRow> {
    sqlx::query_as(SELECT_RUNS_DAILY)
        .bind(tenant)
        .fetch_all(&mut *db.acquire().await.unwrap())
        .await
        .unwrap()
}

pub(super) async fn ledger_runs(db: &Db, tenant: &Uuid7) -> Vec<RunRow> {
    sqlx::query_as(SELECT_LEDGER_RUNS)
        .bind(tenant)
        .bind(LineKind::Runtime.as_str())
        .fetch_all(&mut *db.acquire().await.unwrap())
        .await
        .unwrap()
}

/// Everything a write of lines charges for `tenant`: the rollup, the wallet
/// and the ledger.
pub(super) async fn written(db: &Db, tenant: &Uuid7) -> Written {
    Written {
        usage: usage_daily(db, tenant).await,
        runs: runs_daily(db, tenant).await,
        balance: balance(db, tenant).await,
        ledger: ledger(db, tenant).await,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Written {
    pub(super) usage: Vec<DailyRow>,
    pub(super) runs: Vec<RunRow>,
    pub(super) balance: i64,
    pub(super) ledger: (i64, i64),
}
