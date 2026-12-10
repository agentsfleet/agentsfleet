UPDATE memory.ingest_jobs
   SET attempt_count = attempt_count + 1,
       claimed_at = NULL,
       last_error = $3,
       next_attempt_at = $4,
       updated_at = $2
 WHERE id = $1
