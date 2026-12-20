-- A requested drain finishes once the runner holds no live run. The caller's
-- compare-and-set already holds the row, so the clock is read after the lock.
-- $1 runner · $2 draining · $3 drained · $4 the active run status
UPDATE runner.runners r SET status = $3, updated_at = now()
WHERE r.id = $1 AND r.status = $2
  AND NOT EXISTS (
    SELECT 1 FROM loops.runs l
    LEFT JOIN runner.connections c ON c.id = l.active_connection_id
    WHERE l.runner_id = r.id AND l.status = $4
      AND (
        (l.active_connection_id IS NOT NULL AND c.closed_at IS NULL AND c.heartbeat_expires_at > clock_timestamp())
        OR (l.active_connection_id IS NULL AND l.run_expires_at > clock_timestamp())
      )
  )
RETURNING r.id
