-- Lists all subagent lanes belonging to fleet `$1` in workspace `$2`
-- for the tenant-facing read endpoint.
SELECT id, parent_thread_id, role_name, model_override, workspace_mode,
       status, subagent_spec, created_at, updated_at
  FROM loops.threads
 WHERE fleet_id = $1::uuid
   AND workspace_id = $2::uuid
   AND thread_type = $3::text
   AND parent_thread_id IS NOT NULL
 ORDER BY created_at ASC, id ASC
 LIMIT $4::bigint
