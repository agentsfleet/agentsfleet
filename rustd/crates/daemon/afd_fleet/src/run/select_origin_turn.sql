-- Walk resumes_turn_id from an attempt's turn to the turn that started its
-- continuation chain via indexed PK lookups across `loops.active_turns` and
-- `loops.done_turns`, avoiding full-fleet turn materialization.
WITH RECURSIVE lineage AS (
    SELECT t.id, t.resumes_turn_id, 0 AS depth
      FROM (
          SELECT id, resumes_turn_id
            FROM loops.active_turns
           WHERE id = $1 AND fleet_id = $2 AND workspace_id = $3
          UNION ALL
          SELECT id, resumes_turn_id
            FROM loops.done_turns
           WHERE id = $1 AND fleet_id = $2 AND workspace_id = $3
      ) t
    UNION ALL
    SELECT parent.id, parent.resumes_turn_id, l.depth + 1
      FROM lineage l
      JOIN LATERAL (
          SELECT id, resumes_turn_id
            FROM loops.active_turns
           WHERE id = l.resumes_turn_id AND fleet_id = $2 AND workspace_id = $3
          UNION ALL
          SELECT id, resumes_turn_id
            FROM loops.done_turns
           WHERE id = l.resumes_turn_id AND fleet_id = $2 AND workspace_id = $3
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
SELECT origin.id, origin.actor, origin.producer,
       origin.request_json::text AS request_json,
       connector.slack_person_allowed(
           origin.workspace_id,
           origin.actor,
           $4,
           $5,
           $6
       ) AS slack_person_allowed
  FROM root_id r
  JOIN LATERAL (
      SELECT id, workspace_id, actor, producer, request_json
        FROM loops.active_turns
       WHERE id = r.id AND fleet_id = $2 AND workspace_id = $3
      UNION ALL
      SELECT id, workspace_id, actor, producer, request_json
        FROM loops.done_turns
       WHERE id = r.id AND fleet_id = $2 AND workspace_id = $3
      LIMIT 1
  ) origin ON true
