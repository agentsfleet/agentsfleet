-- Locks the owning fleet (`FOR KEY SHARE`) then requested lanes in ascending
-- primary-key order scoped to `(fleet_id, workspace_id)`, enforcing the global
-- `fleet.fleets -> loops.threads -> loops.runs` lock DAG with zero cross-tenant locks.
--
-- $1 ids::uuid[] · $2 fleet_id · $3 workspace_id
WITH fleet AS MATERIALIZED (
    SELECT f.id
      FROM fleet.fleets f
     WHERE f.id = $2::uuid
       AND f.workspace_id = $3::uuid
       FOR KEY SHARE OF f
)
SELECT s.id, s.status, s.head_checkpoint_id, s.subagent_spec, s.thread_type, s.fleet_id, s.workspace_id, s.tenant_id
  FROM fleet f
  JOIN loops.threads s
    ON s.fleet_id = f.id
   AND s.workspace_id = $3::uuid
   AND s.id = ANY($1::uuid[])
 ORDER BY s.id ASC
   FOR NO KEY UPDATE OF s
