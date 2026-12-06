SELECT EXISTS (
    SELECT 1 FROM runner.decision_calls
    WHERE fleet_id = $1 AND workspace_id = $2
      AND durable_task_id = $3 AND durable_task_generation = $4
      AND action_group_id = $5
      AND accounted_at IS NULL
      AND decision_revision_id IS DISTINCT FROM $6
)
