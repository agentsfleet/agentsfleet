-- The thread a run's context read names, and whether the run still holds it live:
-- active fleet, matching thread fence and active run pointer, and unexpired run or host connection.
-- No row for another runner's run.
--
-- $1 run · $2 runner · $3 active fleet status
SELECT l.fleet_id,
       l.fencing_token,
       l.status,
       l.durable_task_id IS NOT NULL AS durable_task,
       (
           f.status = $3
           AND t.fencing_token = l.fencing_token
           AND t.active_run_id = l.id
           AND (
               (l.active_connection_id IS NOT NULL AND c.closed_at IS NULL AND c.heartbeat_expires_at > statement_timestamp())
               OR (l.active_connection_id IS NULL AND l.run_expires_at > statement_timestamp())
           )
       ) AS live
  FROM loops.runs l
  JOIN loops.threads t ON t.id = l.thread_id AND t.workspace_id = l.workspace_id
  JOIN fleet.fleets f ON f.id = l.fleet_id AND f.workspace_id = l.workspace_id
  LEFT JOIN runner.connections c ON c.id = l.active_connection_id
 WHERE l.id = $1 AND l.runner_id = $2
