SELECT EXISTS (
    SELECT 1
    FROM fleet.task_commits e
    JOIN fleet.tasks t ON t.id = e.durable_task_id
    WHERE e.durable_task_id = $1
      AND e.original_run_id = $2
      AND e.status = $3
      AND t.target->>'head' IS DISTINCT FROM e.expected_head
)
