-- The organization's tasks waiting on this exact head of a pull request in this installation's
-- repository, waiting or blocked after they published it.
SELECT t.id, t.fleet_id, t.workspace_id
FROM fleet.tasks t
JOIN fleet.fleets f ON f.id = t.fleet_id
WHERE f.tenant_id = $1 AND t.wait_head = $2 AND t.status = ANY($3)
  AND t.wait_head IS NOT NULL AND t.wait_cancelled_at IS NULL AND t.terminal_at IS NULL
  AND t.target @> jsonb_build_object('repository_id', $4::bigint, 'installation_id', $5::bigint)
ORDER BY t.id
