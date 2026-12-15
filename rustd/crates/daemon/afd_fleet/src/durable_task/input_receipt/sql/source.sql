SELECT a.id FROM loops.active_turns a
WHERE a.id = $1
  AND a.fleet_id = $2
  AND a.workspace_id = $3
  AND a.interpreted_at IS NOT NULL
  AND a.status = $4
  AND NOT EXISTS (
      SELECT 1 FROM loops.runs r
      WHERE r.turn_id = a.id
        AND r.fleet_id = a.fleet_id
        AND r.status = 'active'
  )
FOR UPDATE
