SELECT count(*)
  FROM memory.ingest_jobs
 WHERE completed_at IS NULL
   AND abandoned_at IS NULL
   AND last_error IS NOT NULL
