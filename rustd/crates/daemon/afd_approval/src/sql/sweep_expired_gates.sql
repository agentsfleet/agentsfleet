-- Expires a bounded batch of overdue pending approval gates atomically (`M266_001` §4).
-- $1 limit · $2 timed_out status · $3 system resolver · $4 detail
WITH due AS (
    SELECT id
    FROM fleet.approval_gates
    WHERE resolved_at IS NULL
      AND expires_at <= statement_timestamp()
    ORDER BY expires_at ASC, id ASC
    LIMIT $1
    FOR UPDATE SKIP LOCKED
)
UPDATE fleet.approval_gates g
SET status = $2,
    resolved_at = statement_timestamp(),
    resolved_by = $3,
    detail = $4,
    updated_at = statement_timestamp()
FROM due
WHERE g.id = due.id
  AND g.resolved_at IS NULL
RETURNING g.id
