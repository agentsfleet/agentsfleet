SELECT durable_task_execution_deadline_at AS execution_deadline
FROM loops.runs
WHERE id = $1
