-- The action is the parsed key of the trusted QuestionAnswer producer. The
-- asking id must independently agree with the gate the action resolved; a
-- chained continuation walks resumes_turn_id back to the originating turn
-- via indexed PK lookups across `loops.active_turns` and `loops.done_turns`.
-- $1 workspace · $2 fleet · $3 action_id · $4 asked_turn_id · $5 access_restore · $6 question
WITH RECURSIVE gate AS MATERIALIZED (
    SELECT g.workspace_id, g.fleet_id, g.turn_id, g.summary,
           g.evidence->>'service' AS service,
           g.call_run_id,
           g.call_number,
           g.approval_type = $5 AS access
      FROM fleet.approvals g
     WHERE g.workspace_id = $1 AND g.fleet_id = $2 AND g.action_id = $3 AND g.turn_id = $4
       AND g.approval_type IN ($5, $6) AND g.resolved_at IS NOT NULL
), lineage AS (
    SELECT t.id, t.resumes_turn_id, 0 AS depth
      FROM gate g
      JOIN LATERAL (
          SELECT id, resumes_turn_id
            FROM loops.active_turns
           WHERE id = g.turn_id AND fleet_id = $2 AND workspace_id = $1
          UNION ALL
          SELECT id, resumes_turn_id
            FROM loops.done_turns
           WHERE id = g.turn_id AND fleet_id = $2 AND workspace_id = $1
          LIMIT 1
      ) t ON true
    UNION ALL
    SELECT parent.id, parent.resumes_turn_id, l.depth + 1
      FROM lineage l
      JOIN LATERAL (
          SELECT id, resumes_turn_id
            FROM loops.active_turns
           WHERE id = l.resumes_turn_id AND fleet_id = $2 AND workspace_id = $1
          UNION ALL
          SELECT id, resumes_turn_id
            FROM loops.done_turns
           WHERE id = l.resumes_turn_id AND fleet_id = $2 AND workspace_id = $1
          LIMIT 1
      ) parent ON true
     WHERE l.resumes_turn_id IS NOT NULL
) CYCLE id SET is_cycle USING path,
root_id AS MATERIALIZED (
    SELECT l.id
      FROM lineage l
     WHERE NOT l.is_cycle
     ORDER BY l.depth DESC
     LIMIT 1
)
SELECT origin.sequence, origin.actor, origin.kind,
       origin.request_json::text AS request,
       CASE WHEN g.access THEN COALESCE(origin.answer_text, g.summary)
            ELSE g.summary END AS answer,
       g.turn_id AS call_turn_id,
       g.access, g.service, g.call_run_id, g.call_number
  FROM gate g
  CROSS JOIN root_id r
  JOIN LATERAL (
      SELECT sequence, actor, kind, request_json, NULL::text AS answer_text
        FROM loops.active_turns
       WHERE id = r.id AND fleet_id = $2 AND workspace_id = $1
      UNION ALL
      SELECT sequence, actor, kind, request_json, answer_text
        FROM loops.done_turns
       WHERE id = r.id AND fleet_id = $2 AND workspace_id = $1
      LIMIT 1
  ) origin ON true
