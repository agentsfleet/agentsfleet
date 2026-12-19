-- Extends one active host connection heartbeat in place after locking and checking liveness.
-- $1 connection_id · $2 runner_id · $3 heartbeat TTL
WITH locked AS MATERIALIZED (
    SELECT id, heartbeat_expires_at
    FROM runner.connections
    WHERE id = $1
      AND runner_id = $2
      AND closed_at IS NULL
    FOR NO KEY UPDATE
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
