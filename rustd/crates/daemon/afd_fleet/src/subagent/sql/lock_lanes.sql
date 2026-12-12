-- Locks root and parent lanes in deterministic primary-key order so concurrent
-- spawns and recursive subtree kills serialize cleanly without deadlocks.
SELECT id, status, head_checkpoint_id, subagent_spec, thread_type, fleet_id, workspace_id, tenant_id
  FROM loops.threads
 WHERE id = ANY($1::uuid[])
 ORDER BY id ASC
   FOR NO KEY UPDATE
