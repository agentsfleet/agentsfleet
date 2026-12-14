WITH abandoned AS (
    UPDATE runner.checkpoints SET abandoned_at = clock_timestamp(), updated_at = now()
    WHERE durable_task_id = $1 AND ready_at IS NULL AND abandoned_at IS NULL
      AND (
          owner_run_id <> $2
          OR owner_fence <> $3
          OR expires_at <= clock_timestamp()
          OR ($4::boolean AND task_state->>'mode' = $5)
      )
    RETURNING id
)
UPDATE runner.checkpoint_pins SET released_at = clock_timestamp(), updated_at = now()
WHERE checkpoint_id IN (SELECT id FROM abandoned) AND released_at IS NULL
