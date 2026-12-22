-- The prompt of a custom subagent role, by `(root_thread_id, name)`.
SELECT system_prompt
  FROM loops.subagent_roles
 WHERE root_thread_id = $1::uuid
   AND name = $2::text
