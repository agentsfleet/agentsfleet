-- Extends one active host connection heartbeat in place (HOT update on `runner.connections`).
-- $1 connection_id · $2 runner_id · $3 heartbeat TTL · $4 optional worker_credits
UPDATE runner.connections
SET heartbeat_expires_at = clock_timestamp() + $3::interval,
    worker_credits = COALESCE($4::integer, worker_credits),
    updated_at = clock_timestamp()
WHERE id = $1
  AND runner_id = $2
  AND closed_at IS NULL
RETURNING heartbeat_expires_at
