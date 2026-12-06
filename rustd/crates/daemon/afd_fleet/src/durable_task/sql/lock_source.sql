SELECT actor, producer, request_json::text AS request_json, reply_provider, reply_address,
       connector.slack_person_allowed(workspace_id, actor, $4, $5, $6) AS slack_person_allowed,
       input_run_id, input_fence, interpreted_at IS NOT NULL AS interpreted
FROM thread.turns
WHERE id = $1 AND thread_id = $2 AND workspace_id = $3
  AND (settled_at IS NULL OR (id = $7 AND status = $8))
FOR UPDATE
