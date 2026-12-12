-- Walks `loops.threads.parent_thread_id` upward from `$1` to compute the lane's
-- root lane, nesting depth (0 for chat/task root, 1 for direct child, 2 for
-- grandchild), and current metadata.
WITH RECURSIVE lineage AS (
    SELECT l.id, l.parent_thread_id, l.fleet_id, l.workspace_id, l.tenant_id,
           l.thread_type, l.role_name, l.workspace_mode, l.status,
           l.head_checkpoint_id, l.subagent_spec, 0::smallint AS hops
      FROM loops.threads l
     WHERE l.id = $1::uuid
    UNION ALL
    SELECT p.id, p.parent_thread_id, p.fleet_id, p.workspace_id, p.tenant_id,
           p.thread_type, p.role_name, p.workspace_mode, p.status,
           p.head_checkpoint_id, p.subagent_spec, (c.hops + 1)::smallint
      FROM loops.threads p
      JOIN lineage c ON c.parent_thread_id = p.id
), self_lane AS (
    SELECT * FROM lineage WHERE hops = 0
), root_lane AS (
    SELECT id AS root_thread_id, thread_type AS root_lane_type, hops AS depth
      FROM lineage
     WHERE parent_thread_id IS NULL
     LIMIT 1
)
SELECT s.id,
       r.root_thread_id,
       r.root_lane_type,
       r.depth,
       s.parent_thread_id,
       s.fleet_id,
       s.workspace_id,
       s.role_name,
       s.workspace_mode,
       s.subagent_spec
  FROM self_lane s
  JOIN root_lane r ON true
