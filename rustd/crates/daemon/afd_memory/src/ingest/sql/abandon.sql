UPDATE memory.ingest_jobs
   SET attempt_count = attempt_count + 1,
       claimed_at = NULL,
       abandoned_at = $3,
       last_error = $4,
       updated_at = $3
 WHERE id = $1
   AND claimed_at = $2
   AND completed_at IS NULL
   AND abandoned_at IS NULL
