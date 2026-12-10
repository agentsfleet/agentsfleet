WITH released AS (
    UPDATE billing.credit_holds
       SET released_at = clock_timestamp(),
           updated_at = clock_timestamp()
     WHERE attempt_id = $1
       AND released_at IS NULL
       AND NOT EXISTS (
           SELECT 1
             FROM billing.usage_settlement_queue q
             JOIN billing.usage_events e ON e.id = q.event_id
            WHERE e.run_id = $1
       )
     RETURNING tenant_id, held_nanos
), locked AS (
    SELECT w.tenant_id
      FROM billing.wallets w
      JOIN released r ON r.tenant_id = w.tenant_id
     FOR NO KEY UPDATE OF w
)
UPDATE billing.wallets w
   SET reserved_nanos = GREATEST(0::bigint, w.reserved_nanos - r.held_nanos),
       updated_at = clock_timestamp()
  FROM released r
  JOIN locked l ON l.tenant_id = r.tenant_id
 WHERE w.tenant_id = r.tenant_id
RETURNING w.tenant_id
