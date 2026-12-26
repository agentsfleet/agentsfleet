-- Active fleets in an organization eligible to answer Slack mentions and DMs,
-- excluding any fleet with an active access restriction on Slack (`vault`, 'slack').
--
-- $1 tenant · $2 active fleet status · $3 vault namespace · $4 provider
SELECT f.id AS fleet_id,
       f.workspace_id AS workspace_id,
       f.name,
       f.status
FROM fleet.fleets f
WHERE f.tenant_id = $1
  AND f.status = $2
  AND NOT EXISTS (
      SELECT 1 FROM fleet.access_restrictions r
       WHERE r.fleet_id = f.id
         AND r.resource_namespace = $3
         AND r.resource_name = $4
  )
ORDER BY f.id
