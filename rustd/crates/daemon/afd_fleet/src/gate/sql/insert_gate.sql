INSERT INTO fleet.approvals
  (id, fleet_id, workspace_id, action_id, tool_name, action_name,
   approval_type, summary, evidence, impact, expires_at,
   status, detail, connection_consent, created_at, updated_at, turn_id)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9::jsonb, $10,
        clock_timestamp() + $11::interval, $12, '', false, now(), now(), $13)
RETURNING expires_at
