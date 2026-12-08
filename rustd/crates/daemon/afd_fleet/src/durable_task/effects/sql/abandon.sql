UPDATE fleet.durable_task_effects e SET status = $2, updated_at = now()
WHERE e.id = $1 AND e.status = $3
  AND (e.issuance_expires_at <= clock_timestamp() OR NOT EXISTS (
      SELECT 1 FROM thread.runs l
      JOIN thread.threads h ON h.id = COALESCE(l.durable_task_id, l.fleet_id)
      JOIN fleet.durable_tasks t ON t.id = e.durable_task_id AND t.fleet_id = e.fleet_id AND t.workspace_id = e.workspace_id
      LEFT JOIN runner.connections lc ON lc.id = l.active_conn_id
      LEFT JOIN runner.connections tc ON tc.id = h.active_conn_id
      WHERE l.id = e.original_run_id AND l.runner_id = e.original_runner_id
        AND l.fencing_token = e.original_fence AND l.status = $4
        AND (CASE
               WHEN l.active_conn_id IS NULL THEN l.run_expires_at
               WHEN lc.closed_at IS NULL THEN LEAST(
                   lc.lease_expires_at,
                   COALESCE(l.durable_task_execution_deadline_at, lc.lease_expires_at)
               )
               ELSE LEAST(
                   lc.closed_at,
                   lc.lease_expires_at,
                   COALESCE(l.durable_task_execution_deadline_at, lc.lease_expires_at)
               )
             END) > clock_timestamp()
        AND (CASE
               WHEN h.active_conn_id IS NULL THEN h.run_expires_at
               WHEN tc.closed_at IS NULL THEN tc.lease_expires_at
               ELSE LEAST(tc.closed_at, tc.lease_expires_at)
             END) > clock_timestamp()
        AND h.last_runner_id = l.runner_id AND h.fencing_token = e.original_fence
        AND t.generation = e.durable_task_generation AND t.stop_generation = e.stop_generation
        AND t.status = $5 AND t.expires_at > clock_timestamp()
  ))
