-- Serialize the handoff with stream replacement. A late writer cannot send
-- a frame once the new opening has reclaimed the untransmitted assignment.
WITH host AS MATERIALIZED (
    SELECT id, connection_id FROM runner.runners
    WHERE id = $1 AND connection_id = $2 AND run_version = $3
    FOR KEY SHARE
)
UPDATE loops.threads s
SET status = $6, updated_at = now()
FROM host h
JOIN loops.runs r ON r.runner_id = h.id AND r.active_connection_id = h.connection_id
WHERE r.id = $4 AND r.status = $7 AND r.settled_at IS NULL
  AND s.id = r.thread_id AND s.active_run_id = r.id AND s.fencing_token = r.fencing_token
  AND s.active_connection_id = h.connection_id AND s.status = $5
