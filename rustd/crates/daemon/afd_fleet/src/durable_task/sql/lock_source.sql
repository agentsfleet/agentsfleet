WITH locked_inbox AS MATERIALIZED (
    SELECT actor, producer, request_json::text AS request_json, reply_provider, reply_address,
           connector.slack_person_allowed(workspace_id, actor, $4, $5, $6) AS slack_person_allowed,
           input_run_id, input_fence, interpreted_at IS NOT NULL AS interpreted
    FROM loops.active_turns
    WHERE id = $1 AND fleet_id = $2 AND workspace_id = $3
    FOR UPDATE
)
SELECT actor, producer, request_json, reply_provider, reply_address,
       slack_person_allowed, input_run_id, input_fence, interpreted
FROM locked_inbox
UNION ALL
SELECT actor, producer, request_json::text AS request_json, reply_provider, reply_address,
       connector.slack_person_allowed(workspace_id, actor, $4, $5, $6) AS slack_person_allowed,
       input_run_id, input_fence, interpreted_at IS NOT NULL AS interpreted
FROM loops.done_turns
WHERE id = $1 AND fleet_id = $2 AND workspace_id = $3
  AND id = $7 AND status = $8
  AND NOT EXISTS (SELECT 1 FROM locked_inbox)
