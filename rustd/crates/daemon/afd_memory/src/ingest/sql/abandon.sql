UPDATE memory.ingest_jobs
   SET attempt_count = attempt_count + 1,
       claimed_at = NULL,
       abandoned_at = $2,
       last_error = $3,
       updated_at = $2
 WHERE id = $1
