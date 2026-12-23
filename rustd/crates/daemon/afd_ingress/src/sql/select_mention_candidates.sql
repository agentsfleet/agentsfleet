-- The fleets of a workspace pinned to one chat channel, excluding any fleet
-- with an active access restriction on the provider (`vault`, provider).
--
-- $1 workspace · $2 readable statuses · $3 mention trigger type · $4 provider
-- $5 channel · $6 vault namespace
SELECT f.id AS fleet_id,
       f.name,
       f.status
FROM fleet.triggers t
JOIN fleet.fleets f ON f.id = t.fleet_id AND f.workspace_id = t.workspace_id
WHERE t.workspace_id = $1
  AND f.status = ANY($2::text[])
  AND t.trigger_type = $3
  AND t.source = $4
  AND t.channel = $5
  AND NOT EXISTS (
      SELECT 1 FROM fleet.access_restrictions r
       WHERE r.fleet_id = f.id
         AND r.resource_namespace = $6
         AND r.resource_name = $4
  )
ORDER BY f.id
