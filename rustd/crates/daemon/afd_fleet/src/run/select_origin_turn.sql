-- Walk resumes_turn_id from an attempt's turn to the turn that started its
-- continuation chain across `loops.active_turns` and `loops.done_turns`.
WITH RECURSIVE all_turns AS (
    SELECT id, fleet_id, workspace_id, actor, producer, request_json, resumes_turn_id
      FROM loops.active_turns
     WHERE fleet_id = $2 AND workspace_id = $3
    UNION ALL
    SELECT id, fleet_id, workspace_id, actor, producer, request_json, resumes_turn_id
      FROM loops.done_turns
     WHERE fleet_id = $2 AND workspace_id = $3
), lineage AS (
    SELECT t.id, t.resumes_turn_id, 0 AS depth
      FROM all_turns t
     WHERE t.id = $1
    UNION ALL
    SELECT parent.id, parent.resumes_turn_id, l.depth + 1
      FROM lineage l
      JOIN all_turns parent
        ON parent.id = l.resumes_turn_id
     WHERE l.resumes_turn_id IS NOT NULL
) CYCLE id SET is_cycle USING path
SELECT origin.id, origin.actor, origin.producer,
       origin.request_json::text AS request_json,
       connector.slack_person_allowed(
           origin.workspace_id,
           origin.actor,
           $4,
           $5,
           $6
       ) AS slack_person_allowed
  FROM all_turns origin
 WHERE origin.id = (
           SELECT l.id
             FROM lineage l
            WHERE NOT l.is_cycle
            ORDER BY l.depth DESC
            LIMIT 1
       )
