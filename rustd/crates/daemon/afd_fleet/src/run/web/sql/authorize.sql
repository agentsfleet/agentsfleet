-- Parent-first share locks (fleet -> thread -> run) and post-lock database clock
-- proof in one statement (M265_002 T9).
--
-- $1 run · $2 runner · $3 active run status
WITH locked_fleet AS MATERIALIZED (
    SELECT f.id, f.status, f.http_egress
    FROM fleet.fleets f
    JOIN thread.runs r ON r.fleet_id = f.id
    WHERE r.id = $1 AND r.runner_id = $2
    FOR SHARE OF f
), locked_thread AS MATERIALIZED (
    SELECT t.id, t.last_runner_id, t.fencing_token,
           CASE
             WHEN t.active_conn_id IS NULL THEN t.run_expires_at
             WHEN c.closed_at IS NULL THEN c.lease_expires_at
             ELSE LEAST(c.closed_at, c.lease_expires_at)
           END AS run_expires_at
    FROM thread.threads t
    JOIN thread.runs r ON t.id = COALESCE(r.durable_task_id, r.fleet_id)
    JOIN locked_fleet f ON f.id = r.fleet_id
    LEFT JOIN runner.connections c ON c.id = t.active_conn_id
    WHERE r.id = $1 AND r.runner_id = $2
    FOR SHARE OF t
), locked_run AS MATERIALIZED (
    SELECT l.id, l.fleet_id, l.workspace_id, e.id AS turn_id,
           l.fencing_token AS fence, l.status AS run_status,
           CASE
             WHEN l.active_conn_id IS NULL THEN l.run_expires_at
             WHEN c.closed_at IS NULL THEN LEAST(
                 c.lease_expires_at,
                 COALESCE(l.durable_task_execution_deadline_at, c.lease_expires_at)
             )
             ELSE LEAST(
                 c.closed_at,
                 c.lease_expires_at,
                 COALESCE(l.durable_task_execution_deadline_at, c.lease_expires_at)
             )
           END AS run_expires_at,
           e.actor,
           f.status AS fleet_status, f.http_egress,
           t.id AS thread_row_id, t.last_runner_id,
           t.fencing_token AS live_seq, t.run_expires_at AS thread_expires_at
    FROM thread.runs l
    JOIN locked_fleet f ON f.id = l.fleet_id
    JOIN locked_thread t ON t.id = COALESCE(l.durable_task_id, l.fleet_id)
    JOIN thread.turns e ON e.id = l.turn_id AND e.thread_id = l.fleet_id
    LEFT JOIN runner.connections c ON c.id = l.active_conn_id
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
