-- Looks up a custom subagent role by `(root_thread_id, name)`.
SELECT id, name, description, system_prompt, write_tools, mcp_tools, subagent_tools
  FROM loops.subagent_roles
 WHERE root_thread_id = $1::uuid
   AND name = $2::text
