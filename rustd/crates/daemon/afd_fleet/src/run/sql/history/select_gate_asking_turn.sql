-- The action is the parsed key of the trusted QuestionAnswer producer. The
-- asking id must independently agree with the gate the action resolved; a
-- chained continuation walks resumes_turn_id back to the originating turn
-- so the model keeps the original request and the question being answered.
WITH RECURSIVE gate AS MATERIALIZED (
    SELECT g.workspace_id, g.fleet_id, g.turn_id, g.proposed_action,
           g.evidence->>'service' AS service,
           g.call_run_id,
           g.call_number,
           g.gate_type = $5 AS access,
           COALESCE(g.evidence->>'kind' = $6, false) AS host,
           (g.connection_consent AND g.status = $7) AS permits_silent_call
      FROM fleet.approval_gates g
     WHERE g.workspace_id = $1 AND g.fleet_id = $2 AND g.action_id = $3 AND g.turn_id = $4
       AND g.gate_type IN ($5, $8) AND g.resolved_at IS NOT NULL
), lineage AS (
    SELECT t.id, t.resumes_turn_id, 0 AS depth
      FROM gate g
      JOIN thread.turns t
        ON t.id = g.turn_id AND t.thread_id = g.fleet_id
       AND t.workspace_id = g.workspace_id
    UNION ALL
    SELECT parent.id, parent.resumes_turn_id, l.depth + 1
      FROM lineage l
      JOIN gate g ON true
      JOIN thread.turns parent
        ON parent.id = l.resumes_turn_id
       AND parent.thread_id = g.fleet_id
       AND parent.workspace_id = g.workspace_id
     WHERE l.resumes_turn_id IS NOT NULL
) CYCLE id SET is_cycle USING path
SELECT origin.sequence, origin.actor, origin.kind,
       origin.request_json::text AS request,
       CASE WHEN g.access THEN COALESCE(origin.answer_text, g.proposed_action)
            ELSE g.proposed_action END AS answer,
       g.turn_id AS call_turn_id,
       g.access, g.host, g.service, g.call_run_id, g.call_number, g.permits_silent_call
  FROM gate g
  JOIN thread.turns origin
    ON origin.id = (SELECT l.id FROM lineage l WHERE NOT l.is_cycle ORDER BY l.depth DESC LIMIT 1)
   AND origin.thread_id = g.fleet_id
   AND origin.workspace_id = g.workspace_id
