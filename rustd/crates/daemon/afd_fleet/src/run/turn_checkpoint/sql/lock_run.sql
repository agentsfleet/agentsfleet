-- Single-statement parent-first ownership guard for ordinary turn checkpoints:
-- workspace -> fleet -> host -> lane -> attempt -> turn -> post-lock clock.
WITH scope AS MATERIALIZED (
    SELECT l.fleet_id, l.workspace_id
    FROM loops.runs l
    WHERE l.id = $1 AND l.runner_id = $2
), workspace AS MATERIALIZED (
    SELECT w.id
    FROM scope sc, LATERAL identity.lock_workspace(sc.workspace_id) w
), fleet AS MATERIALIZED (
    SELECT f.id, f.workspace_id, f.status
    FROM fleet.fleets f
    JOIN scope sc ON f.id = sc.fleet_id
    JOIN workspace w ON w.id = f.workspace_id
    FOR KEY SHARE OF f
), host AS MATERIALIZED (
    SELECT r.id,
           (NOT $7::boolean OR (r.token_hash = $5 AND r.connection_id IS NOT DISTINCT FROM $6))
             AND r.degraded_reason IS NULL
             AND r.status = ANY($8::text[]) AS host_ok
    FROM runner.runners r
    CROSS JOIN fleet
    WHERE r.id = $2
    FOR KEY SHARE OF r
), lane AS MATERIALIZED (
    SELECT s.id, s.fencing_token,
           CASE
             WHEN s.active_connection_id IS NULL THEN s.run_expires_at
             WHEN c.closed_at IS NULL THEN c.heartbeat_expires_at
             ELSE LEAST(c.closed_at, c.heartbeat_expires_at)
           END AS run_expires_at,
           s.last_runner_id, s.active_run_id AS live_attempt_id
    FROM loops.threads s
    JOIN loops.runs l ON s.id = l.thread_id
    JOIN host h ON h.id = l.runner_id
    LEFT JOIN runner.connections c ON c.id = s.active_connection_id
    WHERE l.id = $1 AND l.runner_id = $2
    FOR NO KEY UPDATE OF s
), held AS MATERIALIZED (
    SELECT l.id, l.runner_id, l.fleet_id, l.workspace_id, l.turn_id,
           l.fencing_token AS fence,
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
           l.model, l.provider,
           (l.status = $3) AS run_active,
           t.fencing_token AS thread_fence, t.run_expires_at AS thread_expires_at,
           t.last_runner_id, t.live_attempt_id,
           f.status AS fleet_status, h.host_ok
    FROM loops.runs l
    JOIN lane t ON t.id = l.thread_id
    JOIN fleet f ON f.id = l.fleet_id AND f.workspace_id = l.workspace_id
    JOIN host h ON h.id = l.runner_id
    LEFT JOIN runner.connections c ON c.id = l.active_connection_id
    WHERE l.id = $1 AND l.runner_id = $2
      AND l.durable_task_id IS NULL AND l.durable_task_generation IS NULL
    FOR UPDATE OF l
), inbox_turn AS MATERIALIZED (
    SELECT e.id AS held_turn_id, e.run_fence, e.durable_task_id,
           e.durable_task_generation, FALSE AS settled
    FROM loops.active_turns e
    JOIN held h
      ON e.id = h.turn_id AND e.fleet_id = h.fleet_id AND e.workspace_id = h.workspace_id
    WHERE e.producer IS NOT NULL
    FOR UPDATE OF e
), turn AS MATERIALIZED (
    SELECT * FROM inbox_turn
    UNION ALL
    SELECT m.id AS held_turn_id, m.run_fence, m.durable_task_id,
           m.durable_task_generation, TRUE AS settled
    FROM loops.done_turns m
    JOIN held h
      ON m.id = h.turn_id AND m.fleet_id = h.fleet_id AND m.workspace_id = h.workspace_id
    WHERE m.producer IS NOT NULL
      AND NOT EXISTS (SELECT 1 FROM inbox_turn)
), instant AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM held
    LEFT JOIN LATERAL (SELECT count(*) FROM turn) _locked ON true
)
SELECT h.id, h.fleet_id, h.workspace_id,
       loops.root_asking_turn(h.fleet_id, h.turn_id, $4) AS turn_id,
       h.turn_id AS run_turn_id,
       h.fence, h.run_expires_at, h.thread_fence, h.thread_expires_at,
       h.run_active, h.last_runner_id, h.live_attempt_id,
       h.fleet_status, h.model, h.provider, h.host_ok,
       t.held_turn_id, t.run_fence, t.durable_task_id, t.durable_task_generation,
       COALESCE(t.settled, false) AS settled,
       i.checked_at
FROM held h
CROSS JOIN instant i
LEFT JOIN turn t ON true
