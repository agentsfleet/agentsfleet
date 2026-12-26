SELECT c.fleet_id AS fleet_id, f.workspace_id AS workspace_id, f.status,
       EXISTS (
         SELECT 1
         FROM fleet.access_restrictions r
         WHERE r.fleet_id = c.fleet_id
           AND r.resource_namespace = $5
           AND r.resource_name = $1
       ) AS restricted
FROM connector.channels c
JOIN fleet.fleets f ON f.id = c.fleet_id
WHERE c.provider = $1 AND c.external_account_id = $2 AND c.external_channel_id = $3
  AND f.tenant_id = $4
