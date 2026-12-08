SELECT durable_task_execution_deadline_at AS execution_deadline
FROM exec.attempts
WHERE id = $1
