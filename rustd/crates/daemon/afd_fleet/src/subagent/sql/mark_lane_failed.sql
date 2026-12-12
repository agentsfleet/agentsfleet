-- Marks a subagent lane failed after an unrecoverable boot or setup error.
UPDATE loops.threads
   SET status = $2::text,
       ready_at = NULL,
       active_run_id = NULL,
       active_connection_id = NULL,
       updated_at = now()
 WHERE id = $1::uuid
