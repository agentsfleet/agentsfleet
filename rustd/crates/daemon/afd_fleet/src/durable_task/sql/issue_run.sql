WITH instant AS MATERIALIZED (SELECT clock_timestamp() AS at), started AS (
    UPDATE fleet.durable_tasks t SET status = $4, used_runs = used_runs + 1,
        resource_version = resource_version + 1, updated_at = now()
    FROM thread.runs l CROSS JOIN instant
    WHERE t.id = $2 AND l.id = $1 AND l.durable_task_id = t.id AND l.fleet_id = t.fleet_id AND l.workspace_id = t.workspace_id
      AND t.generation = $5 AND t.status IN ($3, $4) AND t.terminal_at IS NULL
      AND t.expires_at > instant.at AND t.used_runs < t.max_runs
      AND t.used_model_nanos < t.max_model_nanos
      AND t.used_running_nanos < t.max_running_nanos
    RETURNING t.id, t.generation, t.stop_generation,
        LEAST(t.expires_at, instant.at + make_interval(secs => LEAST($6::double precision,
            (t.max_running_nanos - t.used_running_nanos)::double precision / $7::bigint))) AS deadline,
        instant.at
), bound AS (
    UPDATE thread.runs l SET durable_task_generation = s.generation,
        durable_task_stop_generation = s.stop_generation, durable_task_started_at = s.at, durable_task_runtime_accounted_at = s.at,
        durable_task_execution_deadline_at = s.deadline, run_expires_at = LEAST(l.run_expires_at, s.deadline), updated_at = now()
    FROM started s WHERE l.id = $1
    RETURNING l.durable_task_id, l.fencing_token, l.run_expires_at
)
UPDATE thread.threads s SET run_expires_at = b.run_expires_at, updated_at = now()
FROM bound b WHERE s.id = b.durable_task_id AND s.fencing_token = b.fencing_token
RETURNING s.run_expires_at
