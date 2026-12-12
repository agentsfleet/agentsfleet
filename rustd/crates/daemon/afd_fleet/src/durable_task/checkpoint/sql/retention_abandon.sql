UPDATE runner.checkpoints c SET abandoned_at = clock_timestamp(), updated_at = now()
FROM fleet.tasks t
WHERE c.durable_task_id = $1 AND t.id = c.durable_task_id AND c.ready_at IS NULL AND c.abandoned_at IS NULL
  AND (c.expires_at <= clock_timestamp()
       OR t.generation <> (c.task_state->>'durable_task_generation')::bigint
       OR t.stop_generation <> (c.task_state->>'stop_generation')::bigint
       OR t.terminal_at IS NOT NULL
       OR NOT EXISTS (
           SELECT 1
           FROM loops.runs l
           JOIN loops.threads s ON s.id = l.thread_id
           LEFT JOIN runner.connections lc ON lc.id = l.active_connection_id
           LEFT JOIN runner.connections tc ON tc.id = s.active_connection_id
           WHERE l.id = c.owner_run_id AND l.fencing_token = c.owner_fence AND l.status = $2
             AND s.fencing_token = l.fencing_token AND s.last_runner_id = l.runner_id
             AND (CASE
                    WHEN l.active_connection_id IS NULL THEN l.run_expires_at
                    WHEN lc.closed_at IS NULL THEN LEAST(
                        lc.heartbeat_expires_at,
                        COALESCE(l.durable_task_execution_deadline_at, lc.heartbeat_expires_at)
                    )
                    ELSE LEAST(
                        lc.closed_at,
                        lc.heartbeat_expires_at,
                        COALESCE(l.durable_task_execution_deadline_at, lc.heartbeat_expires_at)
                    )
                  END) > clock_timestamp()
             AND (CASE
                    WHEN s.active_connection_id IS NULL THEN s.run_expires_at
                    WHEN tc.closed_at IS NULL THEN tc.heartbeat_expires_at
                    ELSE LEAST(tc.closed_at, tc.heartbeat_expires_at)
                  END) > clock_timestamp()))
