-- Resolves whether `$1` (recipient lane) belongs to the same conversation tree
-- (`root_lane_id`, `fleet_id`, `workspace_id`) as the sender, and whether either
-- is an ancestor of the other so the caller can classify `parent_to_child`,
-- `child_to_parent`, or `peer`.
WITH RECURSIVE recipient_lineage AS (
    SELECT l.id, l.parent_lane_id, l.fleet_id, l.workspace_id, l.status,
           l.role_name, l.workspace_mode, 0::smallint AS hops
      FROM exec.lanes l
     WHERE l.id = $1::uuid
       AND l.fleet_id = $2::uuid
       AND l.workspace_id = $3::uuid
    UNION ALL
    SELECT p.id, p.parent_lane_id, p.fleet_id, p.workspace_id, p.status,
           p.role_name, p.workspace_mode, (c.hops + 1)::smallint
      FROM exec.lanes p
      JOIN recipient_lineage c ON c.parent_lane_id = p.id
), sender_lineage AS (
    SELECT l.id, l.parent_lane_id
      FROM exec.lanes l
     WHERE l.id = $4::uuid
    UNION ALL
    SELECT p.id, p.parent_lane_id
      FROM exec.lanes p
      JOIN sender_lineage c ON c.parent_lane_id = p.id
), recipient_self AS (
    SELECT id, status, role_name, workspace_mode FROM recipient_lineage WHERE hops = 0
), recipient_root AS (
    SELECT id AS root_lane_id FROM recipient_lineage WHERE parent_lane_id IS NULL LIMIT 1
)
SELECT rs.id,
       rs.status,
       rs.role_name,
       rs.workspace_mode,
       rr.root_lane_id,
       EXISTS (SELECT 1 FROM recipient_lineage rl WHERE rl.id = $4::uuid AND rl.hops > 0) AS sender_is_ancestor,
       EXISTS (SELECT 1 FROM sender_lineage sl WHERE sl.id = $1::uuid AND sl.id <> $4::uuid) AS recipient_is_ancestor
  FROM recipient_self rs
  JOIN recipient_root rr ON true
