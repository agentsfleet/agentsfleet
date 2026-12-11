-- Active fleets in a workspace, for direct-message routing and unconfigured-channel hints.
--
-- $1 workspace · $2 active fleet status · $3 GitHub grant name · $4 approved status · $5 grant type
SELECT f.id AS fleet_id,
       f.name,
       f.status,
       g.scope::text AS github_scope
FROM fleet.fleets f
LEFT JOIN connector.integration_grants g
       ON g.fleet_id = f.id AND g.service = $3 AND g.status = $4 AND g.grant_type = $5
WHERE f.workspace_id = $1
  AND f.status = $2
ORDER BY f.id
