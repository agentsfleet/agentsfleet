-- A base nobody can finish any more: every plan saving it was abandoned, ran past its
-- transfer window, or lost its owner run. `$3` is the status of a run still at work.
UPDATE runner.checkpoint_bases b SET retired_at = clock_timestamp(), updated_at = now()
WHERE b.workspace_id = $1 AND b.repository = $2 AND b.ready_at IS NULL AND b.retired_at IS NULL
  AND NOT EXISTS (
      SELECT 1 FROM runner.checkpoints c
      JOIN loops.runs l ON l.id = c.owner_run_id AND l.fencing_token = c.owner_fence AND l.status = $3
      JOIN loops.threads s ON s.id = l.thread_id
          AND s.fencing_token = l.fencing_token AND s.last_runner_id = l.runner_id
      LEFT JOIN runner.connections lc ON lc.id = l.active_connection_id
      LEFT JOIN runner.connections tc ON tc.id = s.active_connection_id
      WHERE c.checkpoint_base_id = b.id AND c.abandoned_at IS NULL AND c.expires_at > clock_timestamp()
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
             END) > clock_timestamp())
