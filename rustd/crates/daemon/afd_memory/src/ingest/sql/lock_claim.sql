SELECT id
  FROM memory.ingest_jobs
 WHERE id = $1
   AND claimed_at = $2
   AND fleet_id = $3
   AND workspace_id = $4
   AND completed_at IS NULL
   AND abandoned_at IS NULL
   FOR NO KEY UPDATE
