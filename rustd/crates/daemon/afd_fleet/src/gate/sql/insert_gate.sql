WITH raised AS (
  INSERT INTO fleet.approvals
    (id, fleet_id, workspace_id, action_id, tool_name, action_name,
     approval_type, summary, evidence, impact, expires_at,
     status, detail, connection_consent, created_at, updated_at, turn_id)
  VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9::jsonb, $10,
          now() + $11::interval, $12, '', false, now(), now(), $13)
  RETURNING id, fleet_id
)
SELECT COUNT(*) FROM (
  SELECT g.id FROM fleet.approvals g, raised
   WHERE g.fleet_id = raised.fleet_id AND g.resolved_at IS NULL
  UNION ALL SELECT id FROM raised
) pending
