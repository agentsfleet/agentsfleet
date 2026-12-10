WITH locked AS MATERIALIZED (
    SELECT id
    FROM fleet.durable_tasks
    WHERE id = $2 AND fleet_id = $7 AND workspace_id = $8
    FOR UPDATE
), instant AS MATERIALIZED (
    SELECT clock_timestamp() AS at FROM locked
), started AS (
    UPDATE fleet.durable_tasks t SET status = $4, used_runs = used_runs + 1,
        resource_version = resource_version + 1, updated_at = now()
    FROM locked
    CROSS JOIN instant
    JOIN exec.attempts l ON l.id = $1 AND l.durable_task_id = locked.id
    WHERE t.id = locked.id AND l.fleet_id = t.fleet_id AND l.workspace_id = t.workspace_id
      AND t.generation = $5 AND t.status IN ($3, $4) AND t.terminal_at IS NULL
    RETURNING t.id, t.generation, t.stop_generation,
        instant.at + make_interval(secs => $6::double precision) AS deadline,
        instant.at
), bound AS (
    UPDATE exec.attempts l SET durable_task_generation = s.generation,
        durable_task_stop_generation = s.stop_generation, durable_task_started_at = s.at, durable_task_runtime_accounted_at = s.at,
        durable_task_execution_deadline_at = s.deadline, run_expires_at = LEAST(l.run_expires_at, s.deadline), updated_at = now()
    FROM started s WHERE l.id = $1
    RETURNING l.durable_task_id, l.fencing_token, l.run_expires_at
)
UPDATE exec.lanes s SET run_expires_at = b.run_expires_at, updated_at = now()
FROM bound b WHERE s.id = b.durable_task_id AND s.fencing_token = b.fencing_token
RETURNING s.run_expires_at
