-- Locks root and parent lanes in deterministic primary-key order scoped to
-- `(fleet_id, workspace_id)` so concurrent spawns, messages, and recursive
-- subtree kills serialize cleanly without deadlocks or cross-tenant locks.
--
-- $1 ids::uuid[] · $2 fleet_id · $3 workspace_id
SELECT id, status, head_checkpoint_id, subagent_spec, thread_type, fleet_id, workspace_id, tenant_id
  FROM loops.threads
 WHERE id = ANY($1::uuid[])
   AND fleet_id = $2::uuid
   AND workspace_id = $3::uuid
 ORDER BY id ASC
   FOR NO KEY UPDATE
