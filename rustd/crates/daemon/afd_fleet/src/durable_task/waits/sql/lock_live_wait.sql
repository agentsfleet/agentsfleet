-- Revalidate the wait observed before HTTP, including a re-arm on the same commit.
-- $1 task · $2 fleet · $3 workspace · $4 bound PR · $5 generation · $6 sequence · $7 hearing states
-- $8 checks before HTTP. A concurrent webhook keeps its progress and its timer.
SELECT resource_version, (wait_state->'checks') IS NOT DISTINCT FROM $8::jsonb AS checks_current
FROM fleet.tasks
WHERE id = $1
  AND fleet_id = $2
  AND workspace_id = $3
  AND target @> $4::jsonb
  AND wait_head = ($4::jsonb->>'head')
  AND generation = $5
  AND (wait_state->>'sequence')::bigint = $6
  AND status = ANY($7)
  AND terminal_at IS NULL
  AND wait_cancelled_at IS NULL
FOR UPDATE
