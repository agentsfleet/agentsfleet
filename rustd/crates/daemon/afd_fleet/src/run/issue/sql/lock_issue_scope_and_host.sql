-- Locks workspace -> active fleet -> host in one statement.
WITH workspace AS MATERIALIZED (
  SELECT id FROM identity.lock_workspace($1)
), fleet AS MATERIALIZED (
  SELECT f.id
  FROM fleet.fleets f
  JOIN workspace w ON w.id = f.workspace_id
  WHERE f.id = $2 AND f.workspace_id = $1 AND f.status = $3
  FOR KEY SHARE OF f
), host AS MATERIALIZED (
  SELECT status, cordon->>'reason' AS cordon_reason, degraded_reason IS NOT NULL AS degraded, run_version,
         decision_platform_model_id IS NOT NULL AS decision_selected,
         (platform_owned OR COALESCE(tenant_id = $7::uuid, FALSE)) AS serves,
         NOT platform_owned AS tenant_owned,
         (NOT $8::boolean OR COALESCE(token_hash = $5 AND connection_id = $6, FALSE)) AS authorized
  FROM runner.runners
  WHERE id = $4 AND EXISTS (SELECT 1 FROM fleet)
  FOR UPDATE
)
SELECT h.status, h.cordon_reason, h.degraded, h.run_version,
       h.decision_selected, h.serves, h.tenant_owned, h.authorized
FROM fleet f
LEFT JOIN host h ON true
