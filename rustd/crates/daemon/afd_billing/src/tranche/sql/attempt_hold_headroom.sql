-- Reads the tenant wallet's available balance together with the attempt's
-- active credit hold and queued usage events in one consistent PostgreSQL
-- snapshot, so concurrent settlement cannot cause a torn read.
-- $1 tenant_id
-- $2 attempt_id
SELECT COALESCE(
           (SELECT w.balance_nanos - w.reserved_nanos
              FROM billing.wallets w
             WHERE w.tenant_id = $1),
           0
       )::bigint AS available_nanos,
       COALESCE(
           (SELECT h.held_nanos
              FROM billing.credit_holds h
             WHERE h.attempt_id = $2
               AND h.released_at IS NULL),
           0
       )::bigint AS held_nanos,
       COALESCE(
           (SELECT SUM(e.charged_nanos)
              FROM billing.usage_events e
              JOIN billing.usage_settlement_queue q ON q.event_id = e.id
             WHERE e.run_id = $2),
           0
       )::bigint AS queued_nanos,
       EXISTS(
           SELECT 1
             FROM billing.usage_events e
            WHERE e.run_id = $2
       ) AS has_events
