-- Parent-first guard for mutating durable-task verbs: workspace -> fleet -> thread -> run -> clock.
WITH scope AS MATERIALIZED (
    SELECT l.fleet_id, l.workspace_id
    FROM loops.runs l
    WHERE l.id = $1 AND l.runner_id = $2
), workspace AS MATERIALIZED (
    SELECT w.id
    FROM scope sc, LATERAL identity.lock_workspace(sc.workspace_id) w
), fleet AS MATERIALIZED (
    SELECT f.id, f.workspace_id, f.status, f.name
    FROM fleet.fleets f
    JOIN scope sc ON f.id = sc.fleet_id
    JOIN workspace w ON w.id = f.workspace_id
    FOR KEY SHARE OF f
), thread AS MATERIALIZED (
    SELECT s.id, s.fencing_token,
           CASE
             WHEN s.active_connection_id IS NULL THEN s.run_expires_at
             WHEN c.closed_at IS NULL THEN c.heartbeat_expires_at
             ELSE LEAST(c.closed_at, c.heartbeat_expires_at)
           END AS run_expires_at,
           s.last_runner_id, s.active_run_id AS live_attempt_id
    FROM loops.threads s
    JOIN loops.runs l ON s.id = l.thread_id
    JOIN fleet f ON f.id = l.fleet_id AND f.workspace_id = l.workspace_id
    LEFT JOIN runner.connections c ON c.id = s.active_connection_id
    WHERE l.id = $1 AND l.runner_id = $2
    FOR NO KEY UPDATE OF s
), held AS MATERIALIZED (
    SELECT l.id AS run_id, l.fleet_id, l.workspace_id, l.tenant_id,
           l.turn_id, l.durable_task_id, l.durable_task_generation, l.durable_task_stop_generation,
           l.fencing_token AS fence, t.fencing_token AS live_fence,
           t.live_attempt_id,
           (l.status = $3) AS run_active,
           (t.last_runner_id = l.runner_id) AS runner_matches,
           f.status AS fleet_status, f.name AS fleet_name,
           l.decision_snapshot,
           l.durable_task_execution_deadline_at AS execution_deadline,
           COALESCE(r.capability_report @> jsonb_build_object($4::text, true), false) AS capable,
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
           t.run_expires_at AS thread_expires_at
    FROM loops.runs l
    JOIN runner.runners r ON r.id = l.runner_id
    JOIN thread t ON t.id = l.thread_id
    JOIN fleet f ON f.id = l.fleet_id AND f.workspace_id = l.workspace_id
    LEFT JOIN runner.connections c ON c.id = l.active_connection_id
    WHERE l.id = $1 AND l.runner_id = $2
    FOR NO KEY UPDATE OF l
), instant AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at FROM held
)
SELECT held.run_id, held.fleet_id, held.workspace_id, held.tenant_id,
       loops.root_asking_turn(held.fleet_id, held.turn_id, $9) AS source_turn_id,
       held.durable_task_id, held.durable_task_generation, held.durable_task_stop_generation,
       held.fence, held.live_fence, held.live_attempt_id,
       held.run_active, held.runner_matches,
       (held.run_expires_at > instant.checked_at
        AND held.thread_expires_at > instant.checked_at
        AND (held.durable_task_id IS NULL
             OR fleet.durable_task_person_allowed(held.durable_task_id, $5, $6, $7, $8)))
           AS heartbeat_and_person_ok,
       held.fleet_status, held.fleet_name,
       held.decision_snapshot, held.execution_deadline, held.capable, instant.checked_at,
       held.run_expires_at, held.thread_expires_at
FROM held CROSS JOIN instant
