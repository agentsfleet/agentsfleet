-- Reads an attempt's active credit hold and any unsettled usage events queued
-- against it so mid-run `deduct` lets the attempt spend its own reservation
-- without exposing other attempts' holds.
-- $1 attempt_id
SELECT COALESCE(
           (SELECT h.held_nanos
              FROM billing.credit_holds h
             WHERE h.attempt_id = $1
               AND h.released_at IS NULL),
           0
       )::bigint AS held_nanos,
       COALESCE(
           (SELECT SUM(e.charged_nanos)
              FROM billing.usage_events e
              JOIN billing.usage_settlement_queue q ON q.event_id = e.id
             WHERE e.run_id = $1),
           0
       )::bigint AS queued_nanos,
       EXISTS(
           SELECT 1
             FROM billing.usage_events e
            WHERE e.run_id = $1
       ) AS has_events
