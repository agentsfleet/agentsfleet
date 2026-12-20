-- The page is bounded first so `LEFT JOIN fleet.activity_counters` probes at most LIMIT rows.
WITH page AS (
    SELECT f.id,
           f.name,
           f.status,
           f.created_at,
           f.updated_at
    FROM fleet.fleets f
    WHERE f.workspace_id = $1
      AND (f.created_at, f.id) < (COALESCE($3::timestamptz, 'infinity'::timestamptz), $4)
    ORDER BY f.created_at DESC, f.id DESC
    LIMIT $2
)
SELECT f.id AS id,
       f.name,
       f.status,
       f.created_at,
       f.updated_at,
       COALESCE(c.event_count, 0) AS event_count,
       COALESCE(c.budget_used_nanos, 0) AS budget_used_nanos
FROM page f
LEFT JOIN fleet.activity_counters c ON c.fleet_id = f.id
ORDER BY f.created_at DESC, f.id DESC
