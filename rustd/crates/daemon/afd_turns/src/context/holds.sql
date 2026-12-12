-- Whether an attempt still holds its lane at its fence.
--
-- $1 lane · $2 attempt · $3 runner · $4 fence · $5 the live run status
SELECT EXISTS (
    SELECT 1
      FROM loops.runs r
      JOIN loops.threads t
        ON t.id = r.thread_id AND t.fencing_token = r.fencing_token
     WHERE r.id = $2 AND r.fleet_id = $1 AND r.runner_id = $3
       AND r.fencing_token = $4 AND r.status = $5
       AND r.durable_task_id IS NULL
)
