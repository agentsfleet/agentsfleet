-- Receipt reads never renew or recreate a park after a later issue consumed it.
SELECT s.fencing_token, pk.expires_at AS park_expires_at
FROM loops.runs l
JOIN loops.threads s
  ON s.id = l.thread_id AND s.last_runner_id = l.runner_id
 AND s.fencing_token = l.fencing_token
JOIN runner.parks pk
  ON pk.thread_id = s.id AND pk.runner_id = l.runner_id
WHERE l.id = $1 AND l.runner_id = $2 AND l.status = $3
  AND l.durable_task_id IS NULL
  AND pk.expires_at > clock_timestamp()
