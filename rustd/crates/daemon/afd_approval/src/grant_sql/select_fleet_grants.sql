SELECT g.id, g.service, g.grant_type, g.status, g.scope::text AS scope,
       g.requested_scope::text AS requested_scope, g.created_at, g.approved_at, g.revoked_at,
       g.requested_reason AS reason
FROM fleet.fleets f
LEFT JOIN connector.integration_grants g ON g.fleet_id = f.id
WHERE f.id = $1 AND f.workspace_id = $2
ORDER BY g.created_at DESC NULLS LAST, g.id DESC NULLS LAST
