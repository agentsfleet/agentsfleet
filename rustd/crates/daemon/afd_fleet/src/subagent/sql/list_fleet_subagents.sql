-- One page of the subagent lanes of fleet `$1` in workspace `$2`, newest first,
-- for the tenant-facing read endpoint. It goes on after the row `($4, $5)` names.
SELECT id, parent_thread_id, role_name, model_override, workspace_mode,
       status, created_at, updated_at
  FROM loops.threads
 WHERE fleet_id = $1::uuid
   AND workspace_id = $2::uuid
   AND thread_type = $3::text
   AND parent_thread_id IS NOT NULL
   AND ($4::timestamptz IS NULL OR (created_at, id) < ($4, $5::uuid))
 ORDER BY created_at DESC, id DESC
 LIMIT $6::bigint
