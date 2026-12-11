UPDATE memory.ingest_jobs
   SET completed_at = $3,
       claimed_at = NULL,
       last_error = NULL,
       updated_at = $3
 WHERE id = $1
   AND claimed_at = $2
   AND completed_at IS NULL
   AND abandoned_at IS NULL
