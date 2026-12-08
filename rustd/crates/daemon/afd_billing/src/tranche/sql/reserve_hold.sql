-- Atomically reserves a per-attempt credit hold for a low-balance wallet so parallel
-- run assignments cannot overdraw `billing.wallets`.
-- $1 tenant_id · $2 hold_id · $3 attempt_id · $4 floor_nanos · $5 hold_size_nanos · $6 ttl
WITH locked AS MATERIALIZED (
    SELECT w.tenant_id,
           w.balance_nanos,
           w.reserved_nanos,
           (w.balance_nanos - w.reserved_nanos) AS available,
           clock_timestamp() AS checked_at
      FROM billing.wallets w
     WHERE w.tenant_id = $1
     FOR NO KEY UPDATE OF w
), existing AS MATERIALIZED (
    SELECT h.held_nanos
      FROM billing.credit_holds h
     WHERE h.attempt_id = $3
       AND h.released_at IS NULL
), plan AS MATERIALIZED (
    SELECT l.tenant_id,
           l.available,
           l.checked_at,
           EXISTS(SELECT 1 FROM existing) AS already_held,
           (l.available = 0 AND $4::bigint = 0 AND l.balance_nanos >= 0 AND l.reserved_nanos = 0) AS zero_admitted,
           CASE
               WHEN EXISTS(SELECT 1 FROM existing) THEN 0::bigint
               WHEN l.available > 0 AND l.available >= $4::bigint
                    THEN LEAST(GREATEST($5::bigint, $4::bigint), l.available)
               ELSE 0::bigint
           END AS hold_amount
      FROM locked l
), inserted AS (
    INSERT INTO billing.credit_holds
        (id, tenant_id, attempt_id, held_nanos, settle_ready, expires_at,
         released_at, created_at, updated_at)
    SELECT $2::uuid, p.tenant_id, $3::uuid, p.hold_amount, FALSE,
           p.checked_at + $6::interval, NULL, p.checked_at, p.checked_at
      FROM plan p
     WHERE p.hold_amount > 0
    ON CONFLICT (attempt_id) DO NOTHING
    RETURNING tenant_id, held_nanos
), reserved AS (
    UPDATE billing.wallets w
       SET reserved_nanos = w.reserved_nanos + i.held_nanos,
           updated_at = (SELECT checked_at FROM locked)
      FROM inserted i
     WHERE w.tenant_id = i.tenant_id
     RETURNING i.held_nanos
)
SELECT EXISTS(SELECT 1 FROM locked) AS wallet_found,
       (EXISTS(SELECT 1 FROM inserted)
        OR COALESCE((SELECT already_held OR zero_admitted FROM plan), FALSE)) AS admitted,
       EXISTS(SELECT 1 FROM inserted) AS newly_held,
       COALESCE((SELECT held_nanos FROM reserved),
                (SELECT held_nanos FROM existing), 0)::bigint AS held_nanos,
       COALESCE((SELECT available FROM locked), 0)::bigint AS available_before
