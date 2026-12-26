SELECT e.id, e.durable_task_id, e.fleet_id, e.workspace_id,
       e.durable_task_generation, e.stop_generation, e.ordinal, e.expected_head, e.tested_tree,
       e.request_digest, e.target, e.status AS state, e.commit_oid, e.created_at
FROM fleet.task_commits e
WHERE e.durable_task_id = $1 AND e.fleet_id = $2 AND e.workspace_id = $3 AND e.ordinal > $4
ORDER BY e.ordinal LIMIT $5
