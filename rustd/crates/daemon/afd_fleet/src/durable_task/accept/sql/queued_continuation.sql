SELECT EXISTS (
    SELECT 1
    FROM thread.turns a
    WHERE a.durable_task_id = $1
      AND a.durable_task_generation = $2
      AND a.settled_at IS NULL
)
