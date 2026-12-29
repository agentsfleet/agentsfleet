-- Finishes the job claimed at $2. One whose claim a forgotten fact moved on
-- since (`tell_forgotten.sql`) is put back instead, due at once.
UPDATE memory.ingest_jobs
   SET completed_at = CASE WHEN claimed_at = $2 THEN $3::timestamptz END,
       claimed_at = NULL,
       last_error = CASE WHEN claimed_at <> $2 THEN last_error END,
       updated_at = $3
 WHERE id = $1
   AND claimed_at >= $2
   -- not a limit: a forgotten fact moves a claim by less than this
   AND claimed_at < $2 + interval '1 second'
   AND completed_at IS NULL
   AND abandoned_at IS NULL
RETURNING completed_at IS NOT NULL
