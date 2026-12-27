-- Returns the id, current generation, and resource version of an unfinished
-- durable task on the same fleet and workspace already bound to the exact same
-- target JSON (such as a duplicate GitHub pull_request webhook for the same PR head).
--
-- $1 fleet · $2 workspace · $3 target JSON · $4 terminal statuses
SELECT id, generation, resource_version
FROM fleet.tasks
WHERE fleet_id = $1
  AND workspace_id = $2
  AND target = $3::jsonb
  AND status <> ALL($4::text[])
ORDER BY created_at DESC
LIMIT 1
