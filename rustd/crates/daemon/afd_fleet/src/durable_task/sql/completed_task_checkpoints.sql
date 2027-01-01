SELECT t.id, t.title, t.status AS state,
       pub.commit_oid AS last_commit
FROM fleet.tasks t
JOIN runner.checkpoints rc
  ON rc.id = t.checkpoint_id
 AND rc.durable_task_id = t.id
 AND rc.workspace_id = t.workspace_id
 AND rc.ready_at IS NOT NULL
 AND rc.abandoned_at IS NULL
LEFT JOIN LATERAL (
    SELECT e.commit_oid
    FROM fleet.task_commits e
    WHERE e.durable_task_id = t.id AND e.fleet_id = t.fleet_id
      AND e.workspace_id = t.workspace_id AND e.status = $3
    ORDER BY e.ordinal DESC LIMIT 1
) pub ON true
WHERE t.fleet_id = $1 AND t.workspace_id = $2
  AND t.terminal_at IS NOT NULL
  AND t.checkpoint_id IS NOT NULL
ORDER BY t.terminal_at DESC, t.id DESC
