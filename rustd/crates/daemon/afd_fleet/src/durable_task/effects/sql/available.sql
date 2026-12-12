SELECT NOT EXISTS (
    SELECT 1 FROM fleet.task_commits e
    WHERE e.durable_task_id = $1 AND e.status IN ($2, $3, $4)
)
