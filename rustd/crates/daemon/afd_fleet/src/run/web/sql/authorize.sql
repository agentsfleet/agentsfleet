-- Parent-first share locks (fleet -> lane -> attempt) and post-lock database clock proof.
--
-- $1 attempt · $2 runner · $3 active run status
WITH locked_fleet AS MATERIALIZED (
    SELECT f.id, f.status, f.http_egress
    FROM fleet.fleets f
    JOIN loops.runs r ON r.fleet_id = f.id
    WHERE r.id = $1 AND r.runner_id = $2
    FOR SHARE OF f
), locked_lane AS MATERIALIZED (
    SELECT t.id, t.last_runner_id, t.fencing_token,
           CASE
             WHEN t.active_connection_id IS NULL THEN t.run_expires_at
             WHEN c.closed_at IS NULL THEN c.heartbeat_expires_at
             ELSE LEAST(c.closed_at, c.heartbeat_expires_at)
           END AS run_expires_at
    FROM loops.threads t
    JOIN loops.runs r ON t.id = r.thread_id
    JOIN locked_fleet f ON f.id = r.fleet_id
    LEFT JOIN runner.connections c ON c.id = t.active_connection_id
    WHERE r.id = $1 AND r.runner_id = $2
    FOR SHARE OF t
), locked_run AS MATERIALIZED (
    SELECT l.id, l.fleet_id, l.workspace_id, e.id AS turn_id,
           l.fencing_token AS fence, l.status AS run_status,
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
           END AS run_expires_at,
           e.actor,
           f.status AS fleet_status, f.http_egress,
           t.id AS thread_row_id, t.last_runner_id,
           t.fencing_token AS live_seq, t.run_expires_at AS thread_expires_at
    FROM loops.runs l
    JOIN locked_fleet f ON f.id = l.fleet_id
    JOIN locked_lane t ON t.id = l.thread_id
    JOIN LATERAL (
        SELECT id, actor FROM (
            SELECT id, actor FROM loops.active_turns WHERE id = l.turn_id AND fleet_id = l.fleet_id
            UNION ALL
            SELECT id, actor FROM loops.done_turns WHERE id = l.turn_id AND fleet_id = l.fleet_id
        ) found
        LIMIT 1
    ) e ON true
    LEFT JOIN runner.connections c ON c.id = l.active_connection_id
    WHERE l.id = $1 AND l.runner_id = $2
    FOR SHARE OF l
), instant AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at FROM locked_run
)
SELECT r.fleet_id, r.workspace_id, r.turn_id, r.fence, r.live_seq, r.actor,
       r.fleet_status, r.http_egress, r.thread_row_id,
       (r.run_status = $3 AND r.run_expires_at > i.checked_at) AS run_live,
       (r.last_runner_id = $2 AND r.live_seq = r.fence AND r.thread_expires_at > i.checked_at) AS thread_holds
FROM locked_run r
CROSS JOIN instant i
