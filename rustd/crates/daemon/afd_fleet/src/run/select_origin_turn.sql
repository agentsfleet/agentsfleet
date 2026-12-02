-- Walk resumes_turn_id from a run's turn to the turn that started its
-- continuation chain, returning the fields needed for fleet-origin gating
-- and server-derived durable-task source identity.
WITH RECURSIVE lineage AS (
    SELECT t.id, t.resumes_turn_id, 0 AS depth
      FROM thread.turns t
     WHERE t.id = $1 AND t.thread_id = $2 AND t.workspace_id = $3
    UNION ALL
    SELECT parent.id, parent.resumes_turn_id, l.depth + 1
      FROM lineage l
      JOIN thread.turns parent
        ON parent.id = l.resumes_turn_id
       AND parent.thread_id = $2
       AND parent.workspace_id = $3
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
  FROM thread.turns origin
 WHERE origin.id = (
           SELECT l.id
             FROM lineage l
            WHERE NOT l.is_cycle
            ORDER BY l.depth DESC
            LIMIT 1
       )
   AND origin.thread_id = $2
   AND origin.workspace_id = $3
