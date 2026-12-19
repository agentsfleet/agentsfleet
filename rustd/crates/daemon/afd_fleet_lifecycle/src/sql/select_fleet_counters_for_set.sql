SELECT f.id AS id,
       COALESCE(c.event_count, 0) AS event_count,
       COALESCE(c.budget_used_nanos, 0) AS budget_used_nanos
FROM fleet.fleets f
LEFT JOIN fleet.activity_counters c ON c.fleet_id = f.id
WHERE f.workspace_id = $1 AND f.id = ANY($2)
