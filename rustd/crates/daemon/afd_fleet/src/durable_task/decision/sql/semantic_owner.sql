SELECT l.durable_task_id, l.decision_snapshot
FROM runner.decision_calls c
JOIN thread.runs l ON l.id = c.original_run_id AND l.runner_id = c.original_runner_id
JOIN runner.runners r ON r.id = l.runner_id AND r.status = $4
JOIN thread.threads s ON s.id = COALESCE(l.durable_task_id, l.fleet_id) AND s.last_runner_id = l.runner_id
JOIN fleet.fleets f ON f.id = c.fleet_id AND f.workspace_id = c.workspace_id
JOIN thread.turns a ON a.id = c.source_turn_id AND a.thread_id = f.id
                       AND a.workspace_id = c.workspace_id
JOIN model.platform_models m ON m.id = c.platform_model_id
                            AND m.decision_enabled
JOIN model.decision_revisions d ON d.id = c.decision_revision_id
                               AND d.platform_model_id = m.id
LEFT JOIN runner.connections lc ON lc.id = l.active_conn_id
LEFT JOIN runner.connections tc ON tc.id = s.active_conn_id
WHERE c.id = $1 AND l.fleet_id = f.id AND l.workspace_id = f.workspace_id
  AND l.status = $2 AND f.status = $3
  AND l.fencing_token = c.fencing_token AND s.fencing_token = c.fencing_token
  AND (CASE
         WHEN l.active_conn_id IS NULL THEN l.run_expires_at
         WHEN lc.closed_at IS NULL THEN LEAST(
             lc.lease_expires_at,
             COALESCE(l.durable_task_execution_deadline_at, lc.lease_expires_at)
         )
         ELSE LEAST(
             lc.closed_at,
             lc.lease_expires_at,
             COALESCE(l.durable_task_execution_deadline_at, lc.lease_expires_at)
         )
       END) > clock_timestamp()
  AND (CASE
         WHEN s.active_conn_id IS NULL THEN s.run_expires_at
         WHEN tc.closed_at IS NULL THEN tc.lease_expires_at
         ELSE LEAST(tc.closed_at, tc.lease_expires_at)
       END) > clock_timestamp()
  AND (
    (a.settled_at IS NULL AND (l.turn_id = c.source_turn_id
         OR (a.input_run_id = l.id AND a.input_fence = c.fencing_token)))
    OR (a.status = $10 AND a.id = thread.root_asking_turn(l.fleet_id, l.turn_id, $9))
  )
  AND (a.producer <> $5 OR connector.slack_person_allowed(a.workspace_id, a.actor, $6, $7, $8))
  AND (l.durable_task_id IS NULL OR fleet.durable_task_person_allowed(l.durable_task_id, $5, $6, $7, $8))
