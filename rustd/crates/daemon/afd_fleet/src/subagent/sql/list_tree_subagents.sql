-- Lists every subagent lane in the conversation tree rooted at `$1`.
WITH RECURSIVE tree AS (
    SELECT l.id, l.parent_lane_id, l.role_name, l.model_override,
           l.workspace_mode, l.status, l.subagent_spec, l.created_at, l.updated_at
      FROM exec.lanes l
     WHERE l.parent_lane_id = $1::uuid
       AND l.fleet_id = $2::uuid
       AND l.workspace_id = $3::uuid
    UNION ALL
    SELECT c.id, c.parent_lane_id, c.role_name, c.model_override,
           c.workspace_mode, c.status, c.subagent_spec, c.created_at, c.updated_at
      FROM exec.lanes c
      JOIN tree t ON c.parent_lane_id = t.id
     WHERE c.fleet_id = $2::uuid
       AND c.workspace_id = $3::uuid
)
SELECT id, parent_lane_id, role_name, model_override, workspace_mode,
       status, subagent_spec, created_at, updated_at
  FROM tree
 ORDER BY created_at ASC, id ASC
