SELECT g.id AS gate_id, g.fleet_id,
       COALESCE(z.name, '') AS fleet_name, g.workspace_id,
       g.action_id, g.tool_name, g.action_name, g.approval_type, g.summary,
       g.evidence::text AS evidence_json, g.impact, g.status, g.detail,
       g.created_at, g.resolved_at, g.resolution
FROM fleet.approvals g
JOIN fleet.fleets z ON z.id = g.fleet_id
WHERE g.workspace_id = $1
  AND ($2 = '' OR g.status = $2)
  AND (g.fleet_id = $3 OR $3 IS NULL)
  AND ($4 = '' OR g.approval_type = $4)
  AND ($5 = false OR (g.created_at, g.id) < ($6::timestamptz, $7::uuid))
ORDER BY g.created_at DESC, g.id DESC
LIMIT $8
