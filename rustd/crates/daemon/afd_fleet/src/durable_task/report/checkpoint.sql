SELECT EXISTS (SELECT 1 FROM runner.checkpoints c
WHERE c.id = $1 AND c.durable_task_id = $2 AND c.owner_run_id = $3
  AND (c.task_state->>'durable_task_generation')::bigint = $4
  AND (c.task_state->>'stop_generation')::bigint = $5
  AND c.ready_at IS NOT NULL AND c.abandoned_at IS NULL
  AND (c.task_state->>'covered_input_sequence')::bigint = $6
  AND (c.task_state->>'effect_watermark')::bigint = $7
  AND ($8::text IS NULL OR c.task_state->>'commit_oid' = $8))
