-- A confirmed steer is visible in the thread even while queued. A settled
-- turn must have opened. Read both ledgers in one snapshot during handoff.
SELECT u.id, u.name, u.media_type, u.size_bytes, u.sha256, u.bucket_reference, u.stored_at
FROM fleet.uploads u
WHERE u.workspace_id = $1 AND u.fleet_id = $2 AND u.id = $4 AND u.stored_at IS NOT NULL
  AND EXISTS (
    SELECT 1
    FROM (
      SELECT request_json FROM loops.active_turns
      WHERE workspace_id = $1 AND fleet_id = $2 AND id = $3 AND producer = $5 AND kind = $6
      UNION ALL
      SELECT request_json FROM loops.done_turns
      WHERE workspace_id = $1 AND fleet_id = $2 AND id = $3 AND producer = $5 AND kind = $6
        AND opened_at IS NOT NULL
    ) AS turn
    WHERE turn.request_json -> 'uploads' @> jsonb_build_array(u.id::text)
  )
