-- Marks a subagent lane failed after an unrecoverable boot or setup error.
UPDATE exec.lanes
   SET status = $2::text,
       ready_at = NULL,
       active_attempt_id = NULL,
       active_conn_id = NULL,
       updated_at = now()
 WHERE id = $1::uuid
