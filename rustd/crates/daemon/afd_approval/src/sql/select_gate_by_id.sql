SELECT g.id AS gate_id, g.fleet_id,
       COALESCE(z.name, '') AS fleet_name, g.workspace_id,
       g.action_id, g.tool_name, g.action_name, g.approval_type, g.summary,
       g.evidence::text AS evidence_json, g.impact, g.status, g.detail,
       g.created_at, g.resolved_at, g.resolution
FROM fleet.approvals g
JOIN fleet.fleets z ON z.id = g.fleet_id
WHERE g.id = $1 AND g.workspace_id = $2
