-- Looks up a custom subagent role by `(root_lane_id, name)`.
SELECT id, name, description, system_prompt, write_tools, mcp_tools, subagent_tools
  FROM exec.subagent_roles
 WHERE root_lane_id = $1::uuid
   AND name = $2::text
