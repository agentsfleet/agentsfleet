SELECT EXISTS (
    SELECT 1
    FROM loops.inbox a
    WHERE a.durable_task_id = $1
      AND a.durable_task_generation = $2
)
