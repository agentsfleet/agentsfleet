-- Counts open (non-terminal) subagent lanes in the tree rooted at `$1`.
WITH RECURSIVE tree AS (
    SELECT l.id, l.status
      FROM loops.threads l
     WHERE l.parent_thread_id = $1::uuid
    UNION ALL
    SELECT c.id, c.status
      FROM loops.threads c
      JOIN tree t ON c.parent_thread_id = t.id
)
SELECT count(*)::bigint
  FROM tree
 WHERE status = ANY($2::text[])
