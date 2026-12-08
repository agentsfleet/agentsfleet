-- Atomically leases a per-replica credit tranche against `billing.wallets.reserved_nanos`
-- when spendable balance (`balance_nanos - reserved_nanos`) meets the high or mid threshold.
-- $1 tenant_id · $2 tranche_id · $3 replica_id · $4 high_threshold · $5 high_size ·
-- $6 mid_threshold · $7 mid_size · $8 ttl · $9 high_tier · $10 mid_tier
WITH locked AS MATERIALIZED (
    SELECT w.tenant_id,
           (w.balance_nanos - w.reserved_nanos) AS available,
           clock_timestamp() AS checked_at
      FROM billing.wallets w
     WHERE w.tenant_id = $1
     FOR NO KEY UPDATE OF w
), chosen AS MATERIALIZED (
    SELECT l.tenant_id,
           l.available,
           l.checked_at,
           CASE
               WHEN l.available >= $4::bigint THEN $9::text
               WHEN l.available >= $6::bigint THEN $10::text
               ELSE NULL
           END AS tier,
           CASE
               WHEN l.available >= $4::bigint THEN $5::bigint
               WHEN l.available >= $6::bigint THEN $7::bigint
               ELSE 0::bigint
           END AS amount
      FROM locked l
), reserved AS (
    UPDATE billing.wallets w
       SET reserved_nanos = w.reserved_nanos + c.amount,
           updated_at = c.checked_at
      FROM chosen c
     WHERE w.tenant_id = c.tenant_id
       AND c.amount > 0
       AND (w.balance_nanos - w.reserved_nanos) >= c.amount
     RETURNING c.tenant_id, c.tier, c.amount, (c.checked_at + $8::interval) AS expires_at, c.checked_at
), inserted AS (
    INSERT INTO billing.credit_tranches
        (id, tenant_id, replica_id, tier, leased_nanos, consumed_nanos,
         expires_at, depleted_at, released_at, created_at, updated_at)
    SELECT $2::uuid, r.tenant_id, $3::uuid, r.tier, r.amount, 0,
           r.expires_at, NULL, NULL, r.checked_at, r.checked_at
      FROM reserved r
    RETURNING id, tier, leased_nanos, expires_at
)
SELECT EXISTS(SELECT 1 FROM locked) AS wallet_found,
       EXISTS(SELECT 1 FROM inserted) AS leased,
       (SELECT tier FROM inserted) AS tier,
       COALESCE((SELECT leased_nanos FROM inserted), 0)::bigint AS leased_nanos,
       (SELECT expires_at FROM inserted) AS expires_at,
       COALESCE((SELECT available FROM locked), 0)::bigint AS available_before
