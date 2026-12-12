use af_crypto::entropy::Entropy;
use afd_billing::Nanos;
use afd_billing::biller::Settlement;
use afd_billing::ledger::log_lines;
use jiff::Timestamp;

use super::Fixture;

pub(super) async fn log_batch(fixture: &Fixture, now: Timestamp, batch: &Settlement) -> i64 {
    log_lines(
        &mut *fixture.pool.acquire().await.expect("pool conn"),
        &Entropy::new(),
        now,
        batch,
    )
    .await
    .expect("log usage batch")
    .as_i64()
}

pub(super) async fn read_daily_totals(fixture: &Fixture) -> (i64, i64) {
    sqlx::query_as(
        "SELECT COALESCE(SUM(charged_nanos), 0)::bigint, COALESCE(SUM(line_count), 0)::bigint \
           FROM billing.usage_daily WHERE tenant_id = $1",
    )
    .bind(&fixture.tenant)
    .fetch_one(&mut *fixture.pool.acquire().await.expect("daily"))
    .await
    .expect("read usage_daily")
}

pub(super) async fn top_up_wallet(fixture: &Fixture, nanos: i64) {
    let amount = Nanos::from_i64(nanos);
    sqlx::query(
        "UPDATE billing.wallets SET balance_nanos = balance_nanos + $2, exhausted_at = NULL \
          WHERE tenant_id = $1",
    )
    .bind(&fixture.tenant)
    .bind(amount.as_i64())
    .execute(&mut *fixture.pool.acquire().await.expect("topup"))
    .await
    .expect("top up");
}
