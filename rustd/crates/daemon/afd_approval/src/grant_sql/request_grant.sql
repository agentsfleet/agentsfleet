-- Asks a person for one grant, on the row ENSURE_GRANT left in place. A revoked grant is
-- asked again and moves back to pending; a pending grant with no open card, or an approved
-- one asked for a scope it does not hold, gets a card; an open card stands and none is
-- raised beside it. The asked scope waits in `requested_scope`, so an approved scope stays
-- in force until a person approves the card.
WITH requested AS MATERIALIZED (
  SELECT id, status, scope FROM connector.integration_grants
  WHERE fleet_id = $1 AND grant_type = $3 AND service = $2
  FOR UPDATE
), open_card AS MATERIALIZED (
  SELECT g.id,
         g.action_id,
         (r.status != $6
          AND g.turn_id = $10
          AND COALESCE((g.evidence->>'connection_consent')::boolean, false)
          AND (($4::jsonb IS NULL AND g.evidence->'scope' = 'null'::jsonb)
               OR g.evidence->'scope' = $4::jsonb)) AS retry_connection_consent
  FROM fleet.approval_gates g
  JOIN requested r ON g.active_grant_id = r.id
), asked AS MATERIALIZED (
  SELECT r.id, r.status FROM requested r
  WHERE r.status = $6
     OR (NOT EXISTS (SELECT 1 FROM open_card)
         AND (r.status = $5
              OR ($4::jsonb IS NOT NULL AND r.scope IS DISTINCT FROM $4::jsonb)))
), reopened AS (
  UPDATE connector.integration_grants g
  SET status          = CASE WHEN a.status = $6 THEN $5 ELSE g.status END,
      requested_scope = CASE WHEN EXISTS (SELECT 1 FROM open_card) THEN g.requested_scope
                             ELSE $4::jsonb END,
      approved_at     = CASE WHEN a.status = $6 THEN NULL ELSE g.approved_at END,
      revoked_at      = CASE WHEN a.status = $6 THEN NULL ELSE g.revoked_at END,
      updated_at      = now()
  FROM asked a
  WHERE g.id = a.id
  RETURNING g.id, a.status AS prior_status
), cleared_consent AS (
  -- A person revoked this grant while its card was open: strip connection
  -- consent from that card in the same statement that moves the grant back to
  -- pending, so neither this retry nor any later retry can auto-approve it.
  UPDATE fleet.approval_gates g
  SET evidence   = g.evidence - 'connection_consent',
      updated_at = now()
  FROM reopened
  WHERE g.active_grant_id = reopened.id
    AND reopened.prior_status = $6
    AND COALESCE((g.evidence->>'connection_consent')::boolean, false)
), raised AS (
  INSERT INTO fleet.approval_gates
    (id, fleet_id, workspace_id, action_id, tool_name, action_name,
     gate_type, proposed_action, evidence, blast_radius, expires_at,
     status, detail, created_at, updated_at, turn_id, active_grant_id)
  SELECT $7, $1, $8, $9, $2, $2,
         $11, $12,
         CASE WHEN $17 AND reopened.prior_status != $6
              THEN $13::jsonb || jsonb_build_object('connection_consent', true)
              ELSE $13::jsonb
         END,
         $14, clock_timestamp() + $15::interval,
         $16, '', now(), now(), $10, reopened.id
  FROM reopened
  WHERE NOT EXISTS (SELECT 1 FROM open_card)
  ON CONFLICT (active_grant_id) DO NOTHING
  RETURNING id, action_id
), resolved_this_turn AS (
  SELECT g.id, g.action_id
  FROM fleet.approval_gates g
  WHERE $17
    AND NOT EXISTS (SELECT 1 FROM asked)
    AND NOT EXISTS (SELECT 1 FROM open_card)
    AND g.fleet_id = $1
    AND g.turn_id = $10
    AND g.gate_type = $11
    AND g.evidence->>'service' = $2
    AND g.evidence->>'kind' = $3
    AND g.status = $18
    AND COALESCE((g.evidence->>'connection_consent')::boolean, false)
    AND (($4::jsonb IS NULL AND g.evidence->'scope' = 'null'::jsonb)
         OR g.evidence->'scope' = $4::jsonb)
  ORDER BY g.resolved_at DESC, g.id DESC
  LIMIT 1
)
SELECT r.id AS grant_id,
       EXISTS (SELECT 1 FROM asked) AS asked,
       (SELECT id FROM raised) AS raised,
       (SELECT action_id FROM raised) AS action,
       (SELECT id FROM open_card) AS open,
       (SELECT action_id FROM open_card WHERE retry_connection_consent) AS open_action,
       (SELECT id FROM resolved_this_turn) AS resolved_gate,
       (SELECT action_id FROM resolved_this_turn) AS resolved_action,
       r.status = $6 AS reopened_revoked
FROM requested r
