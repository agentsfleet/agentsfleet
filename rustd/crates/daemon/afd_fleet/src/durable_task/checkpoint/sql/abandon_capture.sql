WITH abandoned AS (
    UPDATE runner.checkpoints SET abandoned_at = clock_timestamp(), updated_at = now()
    WHERE durable_task_id = $1 AND ready_at IS NULL AND abandoned_at IS NULL
      AND (
          owner_run_id <> $2
          OR owner_fence <> $3
          OR expires_at <= clock_timestamp()
          OR ($4::boolean AND task_state->>'mode' = $5)
      )
    RETURNING id, (
        owner_run_id = $2
        AND owner_fence = $3
        AND expires_at > clock_timestamp()
        AND $4::boolean
        AND task_state->>'mode' = $5
    ) AS release_pin
)
UPDATE runner.checkpoint_pins SET released_at = clock_timestamp(), updated_at = now()
WHERE checkpoint_id IN (SELECT id FROM abandoned WHERE release_pin)
  AND released_at IS NULL
