-- Counts open (non-terminal) subagent lanes in the tree rooted at `$1`.
WITH RECURSIVE tree AS (
    SELECT l.id, l.status
      FROM exec.lanes l
     WHERE l.parent_lane_id = $1::uuid
    UNION ALL
    SELECT c.id, c.status
      FROM exec.lanes c
      JOIN tree t ON c.parent_lane_id = t.id
)
SELECT count(*)::bigint
  FROM tree
 WHERE status = ANY($2::text[])
