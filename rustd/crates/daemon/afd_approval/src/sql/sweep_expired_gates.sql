-- Expires a bounded batch of overdue pending approvals atomically.
-- $1 limit · $2 timed_out status · $3 system resolver · $4 detail · $5 pending status
WITH due AS (
    SELECT id
    FROM fleet.approvals
    WHERE resolved_at IS NULL
      AND expires_at <= statement_timestamp()
    ORDER BY expires_at ASC, id ASC
    LIMIT $1
    FOR UPDATE SKIP LOCKED
), swept AS (
    UPDATE fleet.approvals g
    SET status = $2,
        resolved_at = statement_timestamp(),
        resolution = jsonb_build_object('by', $3::text, 'by_name', NULL),
        detail = $4,
        updated_at = statement_timestamp()
    FROM due
    WHERE g.id = due.id
      AND g.resolved_at IS NULL
    RETURNING g.id, g.workspace_id, g.fleet_id, g.turn_id, g.action_id
)
SELECT s.id AS gate_id,
       s.workspace_id,
       s.fleet_id,
       s.turn_id,
       s.action_id,
       (SELECT COUNT(*) FROM fleet.approvals p
         WHERE p.fleet_id = s.fleet_id
           AND p.resolved_at IS NULL
           AND p.status = $5
           AND p.id NOT IN (SELECT id FROM swept))::bigint AS pending_approvals
FROM swept s
