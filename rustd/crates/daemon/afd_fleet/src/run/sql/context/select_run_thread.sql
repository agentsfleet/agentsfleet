-- The thread a run's context read names, and whether the run still holds it: the run's fleet,
-- its fence and its status, and whether it serves a task, which reads no fleet summary. No row
-- for another runner's run.
--
-- $1 run · $2 runner
SELECT l.fleet_id, l.fencing_token, l.status, l.durable_task_id IS NOT NULL AS durable_task
  FROM exec.attempts l
 WHERE l.id = $1 AND l.runner_id = $2
