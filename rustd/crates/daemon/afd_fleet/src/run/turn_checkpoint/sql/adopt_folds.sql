WITH updated AS (
    UPDATE loops.active_turns
    SET input_run_id = $2, input_fence = $3, updated_at = now()
    WHERE id = ANY($1::uuid[]) AND fleet_id = $4 AND workspace_id = $5
      AND durable_task_id IS NULL AND durable_task_generation IS NULL
      AND (input_fence IS NULL OR input_fence <= $3)
    RETURNING id
)
SELECT clock_timestamp() AS checked_at
FROM (SELECT count(*) FROM updated) _updated
