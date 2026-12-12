SELECT listed AS fleet_id
FROM unnest($2::uuid[]) AS listed
WHERE NOT EXISTS (
  SELECT 1
  FROM runner.parks p
  JOIN loops.threads s ON s.id = p.thread_id
  JOIN fleet.fleets f ON f.id = s.fleet_id
  WHERE p.thread_id = listed AND p.runner_id = $1 AND f.status = $3::text
)
