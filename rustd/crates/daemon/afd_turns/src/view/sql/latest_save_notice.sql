-- The newest size notice of one scope (and, for a task save, one task) in a
-- fleet's history: a refusal means a streak of refused saves is still open.
--
-- $1 fleet · $2 history-only type · $3 refusal kind · $4 resumed kind · $5 scope · $6 task, or ''
SELECT request_json ->> 'kind' = $3 AS refused
  FROM loops.done_turns
 WHERE fleet_id = $1
   AND opened_at IS NOT NULL
   AND kind = $2
   AND request_json ->> 'kind' IN ($3, $4)
   AND request_json ->> 'scope' = $5
   AND (request_json ->> 'durable_task_id') IS NOT DISTINCT FROM NULLIF($6, '')
 ORDER BY created_at DESC, id DESC
 LIMIT 1
