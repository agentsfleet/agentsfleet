-- The workspace's tasks waiting on this exact head of a pull request in this installation's
-- repository, waiting or blocked after they published it; `idx_durable_tasks_live_wait_head`
-- serves it.
SELECT id, fleet_id FROM fleet.durable_tasks
WHERE workspace_id = $1 AND wait_expected_head = $2 AND status = ANY($3)
  AND wait_sequence IS NOT NULL AND wait_cancelled_at IS NULL AND terminal_at IS NULL
  AND target @> jsonb_build_object('repository_id', $4::bigint, 'installation_id', $5::bigint)
ORDER BY id
