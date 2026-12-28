-- Proves the workspace's owning tenant still holds the external account on
-- `provider` while the fleet does not restrict it, taking `FOR SHARE OF c`
-- only on `app.connections` so lock order stays
-- `workspace -> fleet -> thread -> run -> task -> app.connections`.
--
-- $1 workspace · $2 provider · $3 external account · $4 fleet · $5 vault namespace
SELECT c.external_account_id
  FROM identity.workspaces w
  JOIN app.connections c
    ON c.tenant_id = w.tenant_id AND c.provider = $2 AND c.external_account_id = $3
 WHERE w.id = $1
   AND NOT EXISTS (
       SELECT 1 FROM fleet.access_restrictions r
        WHERE r.fleet_id = $4 AND r.resource_namespace = $5 AND r.resource_name = $2
   )
FOR SHARE OF c
