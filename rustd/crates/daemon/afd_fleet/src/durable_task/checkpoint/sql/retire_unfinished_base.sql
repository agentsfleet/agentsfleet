-- A base nobody can finish any more: every plan saving it was abandoned, ran past its
-- transfer window, or lost its owner run. `$3` is the status of a run still at work.
UPDATE runner.checkpoint_bases b SET retired_at = clock_timestamp(), updated_at = now()
WHERE b.workspace_id = $1 AND b.repository = $2 AND b.ready_at IS NULL AND b.retired_at IS NULL
  AND NOT EXISTS (SELECT 1 FROM runner.checkpoints c
        JOIN thread.runs l ON l.id = c.owner_run_id AND l.fencing_token = c.owner_fence AND l.status = $3
        JOIN thread.threads s ON s.id = COALESCE(l.durable_task_id, l.fleet_id)
            AND s.fencing_token = l.fencing_token AND s.last_runner_id = l.runner_id
        WHERE c.checkpoint_base_id = b.id AND c.abandoned_at IS NULL AND c.expires_at > clock_timestamp()
          AND l.run_expires_at > clock_timestamp() AND s.run_expires_at > clock_timestamp())
