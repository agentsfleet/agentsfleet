-- Extends one active host connection heartbeat in place after locking and checking liveness
-- and proving the runner row still holds this active connection and credential digest.
-- $1 connection_id · $2 runner_id · $3 heartbeat TTL · $4 token_hash · $5 active status
WITH locked AS MATERIALIZED (
    SELECT c.id, c.heartbeat_expires_at
    FROM runner.connections c
    JOIN runner.runners r ON r.id = c.runner_id
    WHERE c.id = $1
      AND c.runner_id = $2
      AND c.closed_at IS NULL
      AND r.token_hash = $4
      AND r.connection_id = $1
      AND r.status = $5
    FOR NO KEY UPDATE OF c
), instant AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM locked
    LIMIT 1
)
UPDATE runner.connections c
SET heartbeat_expires_at = i.checked_at + $3::interval,
    updated_at = now()
FROM locked l
CROSS JOIN instant i
WHERE c.id = l.id
  AND l.heartbeat_expires_at > i.checked_at
RETURNING c.heartbeat_expires_at
