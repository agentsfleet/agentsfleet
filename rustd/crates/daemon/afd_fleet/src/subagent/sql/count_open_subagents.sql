-- Counts open (non-terminal) subagent lanes in the tree rooted at `$1`.
-- $1 root_thread_id · $2 open_statuses::text[] · $3 subagent_thread_type
WITH RECURSIVE tree AS (
    SELECT l.id, l.status
      FROM loops.threads l
     WHERE l.parent_thread_id = $1::uuid
       AND l.thread_type = $3::text
    UNION ALL
    SELECT c.id, c.status
      FROM loops.threads c
      JOIN tree t ON c.parent_thread_id = t.id
     WHERE c.thread_type = $3::text
)
SELECT count(*)::bigint
  FROM tree
 WHERE status = ANY($2::text[])
