-- Locks `loops.threads` (`FOR SHARE OF a`) BEFORE `loops.runs` (`FOR SHARE OF l`)
-- in separate MATERIALIZED CTEs, enforcing the daemon-wide lock order
-- `fleet.fleets -> loops.threads -> loops.runs`, then checks expiry on
-- `clock_timestamp()` after both locks are acquired.
--
-- $1 run · $2 runner · $3 the active status
WITH thread AS MATERIALIZED (
    SELECT a.id, a.fencing_token AS live_seq, a.active_run_id
    FROM loops.threads a
    JOIN loops.runs l ON a.id = l.thread_id
    WHERE l.id = $1 AND l.runner_id = $2
    FOR SHARE OF a
), run AS MATERIALIZED (
    SELECT l.fleet_id, l.fencing_token AS own, a.live_seq,
           (a.active_run_id IS NULL OR a.active_run_id = l.id) AS attempt_matches,
           CASE
             WHEN l.active_connection_id IS NULL THEN l.run_expires_at
             WHEN c.closed_at IS NULL THEN LEAST(
                 c.heartbeat_expires_at,
                 COALESCE(l.durable_task_execution_deadline_at, c.heartbeat_expires_at)
             )
             ELSE LEAST(
                 c.closed_at,
                 c.heartbeat_expires_at,
                 COALESCE(l.durable_task_execution_deadline_at, c.heartbeat_expires_at)
             )
           END AS run_expires_at
    FROM loops.runs l
    JOIN thread a ON a.id = l.thread_id
    LEFT JOIN runner.connections c ON c.id = l.active_connection_id
    WHERE l.id = $1 AND l.runner_id = $2
      AND l.status = $3
    FOR SHARE OF l
), clock AS MATERIALIZED (
    SELECT clock_timestamp() AS at FROM run LIMIT 1
)
SELECT r.fleet_id, r.own, r.live_seq, r.attempt_matches
FROM run r
CROSS JOIN clock
WHERE r.run_expires_at > clock.at
LIMIT 1
