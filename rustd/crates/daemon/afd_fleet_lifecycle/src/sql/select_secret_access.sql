-- Which runnable fleets in a workspace explicitly restricted each workspace secret or app.
-- Workspace secrets and connected apps are available to every fleet by default, so listing
-- only active restrictions keeps the query O(restrictions) rather than O(secrets * fleets).
--
-- $1 workspace · $2 active fleet status · $3 vault namespace
SELECT r.resource_name AS secret_name, f.id AS fleet_id, f.name AS fleet_name
  FROM fleet.fleets f
  JOIN fleet.access_restrictions r ON r.fleet_id = f.id
 WHERE f.workspace_id = $1
   AND f.status = $2
   AND r.resource_namespace = $3
 ORDER BY secret_name, fleet_name, fleet_id
