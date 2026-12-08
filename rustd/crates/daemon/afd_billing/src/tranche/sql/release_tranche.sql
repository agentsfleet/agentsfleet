-- Releases unused tranche capacity on graceful replica drain while preserving
-- any consumed-but-unsettled reserve until the async settler debits its usage events.
-- $1 tranche_id · $2 consumed_nanos
WITH locked_tranche AS MATERIALIZED (
    SELECT t.id, t.tenant_id, t.tier, t.leased_nanos,
           LEAST(GREATEST($2::bigint, 0::bigint), t.leased_nanos) AS clamped_consumed,
           clock_timestamp() AS checked_at
      FROM billing.credit_tranches t
     WHERE t.id = $1
       AND t.released_at IS NULL
     FOR UPDATE OF t
), updated_tranche AS (
    UPDATE billing.credit_tranches t
       SET leased_nanos = CASE WHEN lt.clamped_consumed = 0 THEN t.leased_nanos ELSE lt.clamped_consumed END,
           consumed_nanos = lt.clamped_consumed,
           depleted_at = CASE WHEN lt.clamped_consumed > 0 THEN COALESCE(t.depleted_at, lt.checked_at) ELSE t.depleted_at END,
           released_at = CASE WHEN lt.clamped_consumed = 0 THEN lt.checked_at ELSE NULL END,
           updated_at = lt.checked_at
      FROM locked_tranche lt
     WHERE t.id = lt.id
     RETURNING lt.tenant_id, lt.tier, (lt.leased_nanos - lt.clamped_consumed)::bigint AS unused_nanos, lt.checked_at
), locked_wallet AS (
    SELECT w.tenant_id
      FROM billing.wallets w
      JOIN updated_tranche ut ON ut.tenant_id = w.tenant_id
     WHERE ut.unused_nanos > 0
     FOR NO KEY UPDATE OF w
), returned AS (
    UPDATE billing.wallets w
       SET reserved_nanos = GREATEST(0::bigint, w.reserved_nanos - ut.unused_nanos),
           updated_at = ut.checked_at
      FROM updated_tranche ut
      JOIN locked_wallet lw ON lw.tenant_id = ut.tenant_id
     WHERE w.tenant_id = ut.tenant_id
     RETURNING ut.unused_nanos
)
SELECT EXISTS(SELECT 1 FROM updated_tranche) AS released,
       (SELECT tier FROM updated_tranche) AS tier,
       COALESCE((SELECT unused_nanos FROM returned), 0)::bigint AS unused_nanos
