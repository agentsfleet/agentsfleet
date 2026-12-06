WITH RECURSIVE asked AS (
    SELECT l.turn_id AS id, 0 AS depth, l.fleet_id
    FROM runner.decision_calls c
    JOIN thread.runs l ON l.id = c.original_run_id AND l.runner_id = c.original_runner_id
    WHERE c.id = $1
    UNION ALL
    SELECT a.resumes_turn_id, s.depth + 1, s.fleet_id
    FROM asked s
    JOIN thread.turns a ON a.id = s.id AND a.thread_id = s.fleet_id AND a.producer = $9
    JOIN thread.turns n ON n.id = a.resumes_turn_id AND n.thread_id = s.fleet_id
) CYCLE id SET is_cycle USING path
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
WHERE c.id = $1 AND l.fleet_id = f.id AND l.workspace_id = f.workspace_id
  AND l.status = $2 AND f.status = $3
  AND l.fencing_token = c.fencing_token AND s.fencing_token = c.fencing_token
  AND l.run_expires_at > clock_timestamp() AND s.run_expires_at > clock_timestamp()
  AND (
    (a.settled_at IS NULL AND (l.turn_id = c.source_turn_id
         OR (a.input_run_id = l.id AND a.input_fence = c.fencing_token)))
    OR (a.status = $10 AND a.id = (SELECT x.id FROM asked x WHERE NOT x.is_cycle ORDER BY x.depth DESC LIMIT 1))
  )
  AND (a.producer <> $5 OR connector.slack_person_allowed(a.workspace_id, a.actor, $6, $7, $8))
  AND (l.durable_task_id IS NULL OR fleet.durable_task_person_allowed(l.durable_task_id, $5, $6, $7, $8))
