SELECT EXTRACT(EPOCH FROM (
    MIN(
        CASE
            WHEN claimed_at IS NOT NULL THEN GREATEST(next_attempt_at, claimed_at + make_interval(secs => $1))
            ELSE next_attempt_at
        END
    ) - $2::timestamptz
))::double precision
  FROM memory.ingest_jobs
 WHERE completed_at IS NULL
   AND abandoned_at IS NULL
