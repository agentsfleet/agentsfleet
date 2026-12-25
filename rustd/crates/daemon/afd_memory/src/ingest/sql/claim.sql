WITH due AS (
    SELECT id
      FROM memory.ingest_jobs
     WHERE completed_at IS NULL
       AND abandoned_at IS NULL
       AND next_attempt_at <= $1
       AND (claimed_at IS NULL OR claimed_at < $2)
     ORDER BY next_attempt_at ASC, id ASC
     LIMIT $3
       FOR UPDATE SKIP LOCKED
)
UPDATE memory.ingest_jobs j
   SET claimed_at = $1,
       updated_at = $1
  FROM due
 WHERE j.id = due.id
RETURNING j.id, j.fleet_id, j.workspace_id, j.payload_json, j.attempt_count, j.claimed_at, j.created_at
