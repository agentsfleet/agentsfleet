-- Marks a subagent lane failed after an unrecoverable boot or setup error and
-- advances its fencing token so any stale runner cannot act on it.
-- $1 lane_id · $2 failed_status · $3 fleet_id · $4 workspace_id
UPDATE loops.threads
   SET status = $2::text,
       ready_at = NULL,
       active_run_id = NULL,
       active_connection_id = NULL,
       fencing_token = fencing_token + 1,
       updated_at = now()
 WHERE id = $1::uuid
   AND fleet_id = $3::uuid
   AND workspace_id = $4::uuid
