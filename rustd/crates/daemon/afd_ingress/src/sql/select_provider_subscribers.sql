-- Active fleets in a workspace subscribed to a provider's application or webhook events,
-- excluding fleets with an active access restriction on that provider.
--
-- $1 workspace · $2 active fleet status · $3 trigger types · $4 provider · $5 vault namespace
SELECT f.id AS fleet_id,
       f.workspace_id AS workspace_id,
       f.status,
       t.source,
       t.events,
       t.repositories,
       t.verifier_scheme,
       t.verifier_header,
       t.secret_name
FROM fleet.triggers t
JOIN fleet.fleets f ON f.id = t.fleet_id AND f.workspace_id = t.workspace_id
WHERE t.workspace_id = $1
  AND f.status = $2
  AND t.trigger_type = ANY($3::text[])
  AND t.source = $4
  AND NOT EXISTS (
    SELECT 1 FROM fleet.access_restrictions r
     WHERE r.fleet_id = f.id
       AND r.resource_namespace = $5
       AND r.resource_name = $4
  )
ORDER BY f.id
