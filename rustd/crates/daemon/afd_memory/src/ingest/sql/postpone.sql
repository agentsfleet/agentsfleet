UPDATE memory.ingest_jobs
   SET claimed_at = NULL,
       last_error = $3,
       next_attempt_at = $4,
       updated_at = now()
 WHERE id = $1
   AND claimed_at = $2
   AND completed_at IS NULL
   AND abandoned_at IS NULL
