DELETE FROM fleet.repositories r
USING fleet.fleets f
WHERE r.fleet_id = f.id
  AND f.id = $1
  AND f.workspace_id = $2
  AND r.provider = $3
  AND lower(r.repository) = lower($4)
