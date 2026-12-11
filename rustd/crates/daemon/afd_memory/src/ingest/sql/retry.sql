UPDATE memory.ingest_jobs
   SET attempt_count = attempt_count + 1,
       claimed_at = NULL,
       last_error = $4,
       next_attempt_at = $5,
       updated_at = $3
 WHERE id = $1
   AND claimed_at = $2
   AND completed_at IS NULL
   AND abandoned_at IS NULL
