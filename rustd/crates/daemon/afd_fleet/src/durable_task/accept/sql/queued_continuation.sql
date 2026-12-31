SELECT EXISTS (
    SELECT 1
    FROM loops.active_turns a
    WHERE a.durable_task_id = $1
      AND a.durable_task_generation = $2
      AND a.producer IS DISTINCT FROM $3
)
