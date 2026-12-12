-- Locks every descendant subagent lane beneath a locked root lane (`$1`) in ascending
-- primary-key order before checking `WriteFence` (`loops.runs FOR SHARE`),
-- preserving the global `loops.threads -> loops.runs` lock DAG.
-- $1 root_thread_id · $2 fleet_id · $3 workspace_id · $4 subagent_thread_type
WITH RECURSIVE descendants AS (
    SELECT l.id
      FROM loops.threads l
     WHERE l.parent_thread_id = $1::uuid
       AND l.fleet_id = $2::uuid
       AND l.workspace_id = $3::uuid
       AND l.thread_type = $4::text
    UNION ALL
    SELECT c.id
      FROM loops.threads c
      JOIN descendants d ON c.parent_thread_id = d.id
     WHERE c.fleet_id = $2::uuid
       AND c.workspace_id = $3::uuid
       AND c.thread_type = $4::text
)
SELECT l.id
  FROM loops.threads l
 WHERE l.id IN (SELECT DISTINCT id FROM descendants)
 ORDER BY l.id ASC
   FOR NO KEY UPDATE
